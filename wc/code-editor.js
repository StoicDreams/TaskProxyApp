/*
 * A code editor for the File Explorer, with no dependencies. The text and the caret are a <textarea>, drawn
 * transparent over a layer that draws the lines in view with their highlighting. The textarea keeps the browser's
 * own editing, selection and undo; edits made here, such as indenting and replacing, go through insertText so undo
 * still has them.
 *
 * Highlighting comes from Rust (services/highlight.rs through webui.proxy.highlight): the document is opened with
 * its text, each edit sends only the lines it replaced, and the lines in view are asked for. Tokens name a class,
 * colored here from --code-* variables, and are drawn with textContent, so a file's text never becomes markup.
 *
 * Events: `change` (detail { dirty }) on every edit, and `save` on Ctrl+S.
 */
"use strict"
{
    /** Lines drawn above and below the ones in view, so scrolling a little shows text already drawn. */
    const MARGIN = 40;
    /** Text this long or longer is shown, but not edited: a textarea holding more gets slow to type in. */
    const EDIT_LIMIT = 5 * 1024 * 1024;
    /** The most matches Find counts, so a search for a common letter in a large file stays quick. */
    const MOST_MATCHES = 10000;
    const OPENERS = { '(': ')', '[': ']', '{': '}' };
    const CLOSERS = { ')': '(', ']': '[', '}': '{' };
    let nextDoc = 0;

    /** Tabs, or the most common width of space indents, from the file itself. Four spaces for a file with neither. */
    function detectIndent(text) {
        let tabs = 0;
        const widths = new Map();
        let previous = 0;
        const lines = text.split('\n', 2000);
        for (const line of lines) {
            if (line.startsWith('\t')) {
                tabs++;
                continue;
            }
            const spaces = line.match(/^ +(?=\S)/)?.[0].length || 0;
            const step = Math.abs(spaces - previous);
            if (step >= 2 && step <= 8) widths.set(step, (widths.get(step) || 0) + 1);
            previous = spaces;
        }
        const [width] = [...widths.entries()].sort((a, b) => b[1] - a[1])[0] || [4];
        const spaced = [...widths.values()].reduce((sum, count) => sum + count, 0);
        return tabs > spaced ? '\t' : ' '.repeat(width);
    }

    /** The index of the line holding `offset`, and where that line starts. */
    function lineAt(text, offset) {
        let line = 0;
        let start = 0;
        for (let at = text.indexOf('\n'); at !== -1 && at < offset; at = text.indexOf('\n', at + 1)) {
            line++;
            start = at + 1;
        }
        return { line, start };
    }

    /**
     * A replacement as String.replace fills it in, for one match, from the arguments its replacer gets: $$, $&, $`,
     * $', $1 to $99, and $<name>.
     */
    function expandReplacement(template, found) {
        const hasNames = typeof found[found.length - 1] === 'object' && found[found.length - 1] !== null;
        const groups = hasNames ? found[found.length - 1] : undefined;
        const whole = found[found.length - (hasNames ? 2 : 1)];
        const offset = found[found.length - (hasNames ? 3 : 2)];
        const match = found[0];
        const captures = found.slice(1, found.length - (hasNames ? 3 : 2));
        return template.replace(/\$(\$|&|`|'|\d{1,2}|<([^>]*)>)/g, (token, what, name) => {
            if (what === '$') return '$';
            if (what === '&') return match;
            if (what === '`') return whole.slice(0, offset);
            if (what === "'") return whole.slice(offset + match.length);
            if (name !== undefined) return groups ? `${groups[name] ?? ''}` : token;
            let index = Number(what);
            // $12 with fewer than twelve groups is $1 followed by 2.
            if (index > captures.length && what.length === 2) {
                index = Number(what[0]);
                return index >= 1 && index <= captures.length ? `${captures[index - 1] ?? ''}${what[1]}` : token;
            }
            return index >= 1 && index <= captures.length ? `${captures[index - 1] ?? ''}` : token;
        });
    }

    /** How wide a line is drawn, in characters, with a tab as four. */
    function lineWidth(line) {
        return line.includes('\t') ? line.replace(/\t/g, '    ').length : line.length;
    }

    function escapeRegex(text) {
        return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    }

    webui.define("app-code-editor", {
        linkCss: false,
        preload: 'icon',
        constructor() {
            const t = this;
            t._scroller = t.template.querySelector('.scroller');
            t._sizer = t.template.querySelector('.sizer');
            t._area = t.template.querySelector('textarea');
            t._layer = t.template.querySelector('.layer');
            t._marks = t.template.querySelector('.marks');
            t._gutter = t.template.querySelector('.gutter-lines');
            t._probe = t.template.querySelector('.probe');
            t._findBar = t.template.querySelector('.find-bar');
            t._findInput = t.template.querySelector('input.find');
            t._replaceInput = t.template.querySelector('input.replace');
            t._replaceRow = t.template.querySelector('.replace-row');
            t._count = t.template.querySelector('.count');
            t._caseToggle = t.template.querySelector('button.case');
            t._regexToggle = t.template.querySelector('button.regex');
            t._gotoBar = t.template.querySelector('.goto-bar');
            t._gotoInput = t.template.querySelector('input.goto');
            t._status = t.template.querySelector('.status');
            t._lines = [''];
            t._value = '';
            t._saved = '';
            t._tokens = new Map();
            t._version = 0;
            t._docId = '';
            t._path = '';
            t._indent = '    ';
            t._matches = [];
            t._match = -1;
            t._readOnly = false;
            // Where the selection was before an edit tells which part of the text it changed (changedRange).
            t._area.addEventListener('beforeinput', () => t.noteSelection());
            t._area.addEventListener('input', () => t.onInput());
            // The editor's own change event says whether there are changes, so the textarea's stays inside.
            t._area.addEventListener('change', ev => ev.stopPropagation());
            t._area.addEventListener('keydown', ev => t.onKeyDown(ev));
            t._area.addEventListener('select', () => t.drawMarks());
            t._area.addEventListener('click', () => t.drawMarks());
            t._area.addEventListener('keyup', () => t.drawMarks());
            t._scroller.addEventListener('scroll', () => t.onScroll());
            t._findInput.addEventListener('input', () => t.find({ keep: true }));
            t._findInput.addEventListener('keydown', ev => {
                if (ev.key === 'Enter') {
                    ev.preventDefault();
                    t.nextMatch(ev.shiftKey ? -1 : 1);
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    t.closeFind();
                }
            });
            t._replaceInput.addEventListener('keydown', ev => {
                if (ev.key === 'Enter') {
                    ev.preventDefault();
                    t.replaceOne();
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    t.closeFind();
                }
            });
            t._gotoInput.addEventListener('keydown', ev => {
                if (ev.key === 'Enter') {
                    ev.preventDefault();
                    t.goToLine(Number(t._gotoInput.value));
                    t._gotoBar.hidden = true;
                    t._area.focus();
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    t._gotoBar.hidden = true;
                    t._area.focus();
                }
            });
            [t._caseToggle, t._regexToggle].forEach(button => button.addEventListener('click', () => {
                button.setAttribute('aria-pressed', `${button.getAttribute('aria-pressed') !== 'true'}`);
                t.find({ keep: true });
            }));
            t.template.querySelector('button.prev').addEventListener('click', () => t.nextMatch(-1));
            t.template.querySelector('button.next').addEventListener('click', () => t.nextMatch(1));
            t.template.querySelector('button.replace-one').addEventListener('click', () => t.replaceOne());
            t.template.querySelector('button.replace-all').addEventListener('click', () => t.replaceAll());
            t.template.querySelector('button.close-find').addEventListener('click', () => t.closeFind());
        },
        attr: ['readonly'],
        attrChanged(property, value) {
            if (property === 'readonly') this.readOnly = value !== null && value !== false;
        },
        connected() {
            const t = this;
            if (!t._resize && typeof ResizeObserver === 'function') {
                t._resize = new ResizeObserver(() => t.draw());
                t._resize.observe(t._scroller);
            }
            t.draw();
        },
        disconnected() {
            const t = this;
            t._resize?.disconnect();
            t._resize = null;
            clearTimeout(t._askTimer);
            if (t._docId) {
                const docId = t._docId;
                t.send(() => webui.proxy?.highlight?.close(docId));
            }
            t._docId = '';
        },
        props: {
            /** The text as edited. Lines end with `\n`, as a textarea's do. */
            value: {
                get() { return this._value; },
                set(text) { this.setValue(text, this._path); },
            },
            /** Whether the text differs from what was last set or marked saved. */
            dirty: {
                // Lengths first: comparing two long texts of different lengths needn't look at them.
                get() { return this._value.length !== this._saved.length || this._value !== this._saved; },
            },
            readOnly: {
                get() { return this._readOnly; },
                set(on) {
                    this._readOnly = !!on;
                    this._area.readOnly = this._readOnly || !!this._tooLarge;
                    this._replaceRow.hidden = this._area.readOnly;
                },
            },
            /** The syntax the text is highlighted as, such as "Rust", once highlighting has started. */
            syntax: {
                get() { return this._syntax || ''; },
            },
            /** Whether the text is too large to edit, which shows it read-only. */
            tooLarge: {
                get() { return !!this._tooLarge; },
            },
        },
        /**
         * Shows `text` from the file at `path` (which picks its highlighting), as saved. `saved`, when given, is the
         * text as saved, for a draft shown with changes that aren't saved yet.
         */
        setValue(text, path = '', saved) {
            const t = this;
            const value = `${text ?? ''}`.replace(/\r\n?/g, '\n');
            t._path = path || '';
            t._value = value;
            t._saved = saved === undefined ? value : `${saved}`.replace(/\r\n?/g, '\n');
            t._lines = value.split('\n');
            t._hint = null;
            t.indexLines();
            t._tooLarge = value.length >= EDIT_LIMIT;
            t.readOnly = t._readOnly;
            t._area.value = value;
            t._indent = detectIndent(value);
            t._tokens = new Map();
            t._version++;
            t._syntax = '';
            t.sizeText();
            t._scroller.scrollTop = 0;
            t._scroller.scrollLeft = 0;
            t.openHighlight();
            t.draw();
            if (!t._findBar.hidden) t.find({ keep: true });
            t.drawStatus();
        },
        /**
         * `text` is what is saved now: the text as it was sent to be saved, which can be older than what is in the
         * editor by the time the save finishes. Changes typed since then are still changes.
         */
        markSaved(text = this._value) {
            const t = this;
            t._saved = `${text}`.replace(/\r\n?/g, '\n');
            t.dispatchEvent(new CustomEvent('change', { detail: { dirty: t.dirty } }));
        },
        focus() {
            this._area.focus();
        },
        /**
         * Runs `work` once everything sent to Rust before it is done, so edits reach Rust's copy in the order they
         * were made, and tokens are asked for after the edits before them.
         */
        send(work) {
            const t = this;
            const next = (t._sending || Promise.resolve()).then(work, work);
            t._sending = next.catch(() => undefined);
            return next;
        },
        /** Highlighting stops, as when Rust can't keep the text, and the text is drawn plain. */
        stopHighlight() {
            const t = this;
            t._docId = '';
            t._tokens = new Map();
            t.draw();
        },
        async openHighlight() {
            const t = this;
            const proxy = webui.proxy?.highlight;
            if (!proxy) return;
            if (t._docId) {
                const old = t._docId;
                t.send(() => proxy.close(old));
            }
            const docId = t._docId = `editor-${Date.now().toString(36)}-${nextDoc++}`;
            const text = t._value;
            const syntax = await t.send(() => proxy.open(docId, t._path, text));
            if (docId !== t._docId) return;
            if (syntax === undefined) {
                // Too large for Rust to keep, or it failed: the text is drawn plain.
                t.stopHighlight();
                return;
            }
            t._syntax = syntax || '';
            t.drawStatus();
            t.askTokens();
        },
        /** Sizes the area to the text, so the scroller scrolls it and the layer with it. */
        sizeText() {
            const t = this;
            const metrics = t.metrics();
            const longest = t._longest?.width ?? 0;
            t._sizer.style.height = `${t._lines.length * metrics.line + metrics.pad * 2}px`;
            t._sizer.style.width = `${(longest + 2) * metrics.char + metrics.pad * 2}px`;
        },
        /**
         * Where each line starts in the text, and which line is the longest, kept as edits come, so an edit finds the
         * lines it touched, and the width the text needs, without going through all of it.
         */
        indexLines() {
            const t = this;
            const starts = new Array(t._lines.length);
            let at = 0;
            for (let index = 0; index < t._lines.length; index++) {
                starts[index] = at;
                at += t._lines[index].length + 1;
            }
            t._starts = starts;
            t.measureAll();
        },
        measureAll() {
            const t = this;
            let longest = { width: 0, line: 0 };
            t._lines.forEach((line, index) => {
                const width = lineWidth(line);
                if (width > longest.width) longest = { width, line: index };
            });
            t._longest = longest;
        },
        /** The line holding `offset`. */
        lineOf(offset) {
            const starts = this._starts;
            let low = 0;
            let high = starts.length - 1;
            while (low < high) {
                const middle = (low + high + 1) >> 1;
                if (starts[middle] <= offset) low = middle;
                else high = middle - 1;
            }
            return low;
        },
        /** Notes the selection an edit is about to replace. */
        noteSelection(start = this._area.selectionStart, end = this._area.selectionEnd) {
            this._hint = { start, end, length: this._area.value.length };
        },
        /**
         * The part of the text an edit changed, `{start, oldEnd, newEnd}`, found from the selection before it rather
         * than by comparing all of the text, or null when that can't be told, as after undo.
         */
        changedRange(old, value) {
            const t = this;
            const hint = t._hint;
            t._hint = null;
            if (!hint || hint.length !== old.length) return null;
            const area = t._area;
            // A key like Backspace changes the character before the selection, so the check starts one before it.
            let start = Math.max(0, Math.min(hint.start, area.selectionStart) - 1);
            if (start > old.length || old.slice(0, start) !== value.slice(0, start)) return null;
            while (start < old.length && start < value.length && old[start] === value[start]) start++;
            const most = Math.min(old.length, value.length) - start;
            let tail = Math.max(0, Math.min(most, old.length - hint.end - 1, value.length - area.selectionEnd - 1));
            if (tail && old.slice(old.length - tail) !== value.slice(value.length - tail)) return null;
            while (tail < most && old[old.length - 1 - tail] === value[value.length - 1 - tail]) tail++;
            return { start, oldEnd: old.length - tail, newEnd: value.length - tail };
        },
        /** The height of a line and width of a character, measured once drawn. jsdom has no sizes, so it has defaults. */
        metrics() {
            const t = this;
            if (t._metrics?.line) return t._metrics;
            const rect = t._probe.getBoundingClientRect?.();
            const line = rect?.height || 0;
            const char = rect?.width ? rect.width / 10 : 0;
            const result = { line: line || 20, char: char || 8, pad: 8 };
            if (line) t._metrics = result;
            return result;
        },
        /** The lines in view, plus `margin` lines either side. */
        visibleRange(margin = MARGIN) {
            const t = this;
            const metrics = t.metrics();
            const height = t._scroller.clientHeight || 600;
            const first = Math.max(0, Math.floor((t._scroller.scrollTop - metrics.pad) / metrics.line) - margin);
            const last = Math.min(t._lines.length, Math.ceil((t._scroller.scrollTop + height) / metrics.line) + margin);
            return { first, last };
        },
        /** Scrolled: drawn again once the lines in view reach past the margin drawn around them. */
        onScroll() {
            const t = this;
            t._gutter.style.transform = `translateY(${-t._scroller.scrollTop}px)`;
            const { first, last } = t.visibleRange(0);
            if (!t._drawn || first < t._drawn.first || last > t._drawn.last) t.draw();
        },
        /** Draws the lines in view, with the tokens known for them, and their numbers. */
        draw() {
            const t = this;
            const metrics = t.metrics();
            // The margin either side means small scrolls don't draw again. The tokens asked for are for these same
            // lines, so every line drawn gets its tokens, and a reply never leaves lines still waiting.
            const { first, last } = t.visibleRange();
            t._drawn = { first, last };
            const lines = [];
            const numbers = [];
            let missing = false;
            for (let index = first; index < last; index++) {
                const text = t._lines[index] ?? '';
                const row = document.createElement('div');
                row.className = 'line';
                row.dataset.line = `${index + 1}`;
                const runs = t._tokens.get(index);
                if (!runs) missing = true;
                if (runs && runs.length) {
                    let at = 0;
                    for (const [length, kind] of runs) {
                        const piece = text.slice(at, at + length);
                        at += length;
                        if (!kind) {
                            row.append(piece);
                            continue;
                        }
                        const span = document.createElement('span');
                        span.className = `t-${kind}`;
                        span.textContent = piece;
                        row.appendChild(span);
                    }
                    if (at < text.length) row.append(text.slice(at));
                } else {
                    row.textContent = text;
                }
                // An empty line still takes its height.
                if (!text) row.append('​');
                lines.push(row);
                const number = document.createElement('div');
                number.textContent = `${index + 1}`;
                numbers.push(number);
            }
            t._layer.style.top = `${first * metrics.line + metrics.pad}px`;
            t._layer.replaceChildren(...lines);
            t._gutter.style.paddingTop = `${first * metrics.line + metrics.pad}px`;
            t._gutter.replaceChildren(...numbers);
            t._gutter.style.transform = `translateY(${-t._scroller.scrollTop}px)`;
            t.drawMarks();
            if (missing) t.askTokens();
        },
        /** Asks for the tokens of the lines in view, once edits and scrolling have paused. */
        askTokens() {
            const t = this;
            clearTimeout(t._askTimer);
            t._askTimer = setTimeout(async () => {
                if (!t._docId || !webui.proxy?.highlight) return;
                const { first, last } = t.visibleRange();
                const version = t._version;
                const docId = t._docId;
                const tokens = await t.send(() => webui.proxy.highlight.lines(docId, first, last));
                if (!Array.isArray(tokens) || version !== t._version || docId !== t._docId) return;
                // A line the reply has no tokens for is drawn plain, rather than asked for again and again.
                for (let line = first; line < last; line++) t._tokens.set(line, tokens[line - first] || []);
                t.draw();
            }, 30);
        },
        /** The textarea changed: finds the lines that changed, keeps the tokens before them, and tells Rust. */
        onInput() {
            const t = this;
            const value = t._area.value;
            if (value === t._value) {
                t._hint = null;
                return;
            }
            const edit = t.editLines(t._value, value);
            const { from, replaced } = edit;
            t._value = value;
            t._version++;
            // Tokens after the change can change too, such as when a comment is opened.
            for (const line of [...t._tokens.keys()]) if (line >= from) t._tokens.delete(line);
            if (t._docId && webui.proxy?.highlight) {
                const docId = t._docId;
                const removedTo = edit.removedTo;
                t.send(() => webui.proxy.highlight.edit(docId, from, removedTo, replaced)).then(sent => {
                    // Rust no longer has the text as it is here, so its tokens would split the lines wrongly.
                    if (sent === false && docId === t._docId) t.stopHighlight();
                });
            }
            t.sizeText();
            t.draw();
            if (!t._findBar.hidden) t.find({ keep: true });
            t.drawStatus();
            t.dispatchEvent(new CustomEvent('change', { detail: { dirty: t.dirty } }));
        },
        /**
         * Puts an edit from `old` to `value` into the lines, and returns which lines it replaced: `{from, removedTo,
         * replaced}`. Only the lines the edit touched are split again, so typing in a long file stays quick. When the
         * part changed can't be told from the selection, the whole text is compared.
         */
        editLines(old, value) {
            const t = this;
            const range = t.changedRange(old, value);
            if (range) {
                const from = t.lineOf(range.start);
                const to = t.lineOf(range.oldEnd);
                const delta = value.length - old.length;
                const oldLineEnd = to + 1 < t._lines.length ? t._starts[to + 1] - 1 : old.length;
                const replaced = value.slice(t._starts[from], oldLineEnd + delta).split('\n');
                const removed = to - from + 1;
                // A paste of very many lines is put in whole, rather than as arguments to splice.
                if (replaced.length <= 10000) {
                    t._lines.splice(from, removed, ...replaced);
                    const starts = [];
                    let at = t._starts[from];
                    for (const line of replaced) {
                        starts.push(at);
                        at += line.length + 1;
                    }
                    t._starts.splice(from, removed, ...starts);
                    for (let index = from + replaced.length; index < t._starts.length; index++) t._starts[index] += delta;
                    let widest = { width: -1, line: from };
                    replaced.forEach((line, index) => {
                        const width = lineWidth(line);
                        if (width > widest.width) widest = { width, line: from + index };
                    });
                    const longest = t._longest;
                    if (longest.line >= from && longest.line < from + removed) {
                        // The longest line was edited: only when it got shorter must every line be measured again.
                        if (widest.width >= longest.width) t._longest = widest;
                        else t.measureAll();
                    } else {
                        const kept = { width: longest.width, line: longest.line >= from + removed ? longest.line + replaced.length - removed : longest.line };
                        t._longest = widest.width > kept.width ? widest : kept;
                    }
                    return { from, removedTo: from + removed, replaced };
                }
            }
            const before = t._lines;
            const after = value.split('\n');
            let from = 0;
            const most = Math.min(before.length, after.length);
            while (from < most && before[from] === after[from]) from++;
            let tail = 0;
            while (tail < most - from && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail++;
            t._lines = after;
            t.indexLines();
            return { from, removedTo: before.length - tail, replaced: after.slice(from, after.length - tail) };
        },
        /**
         * Replaces the selection with `text` as typing would, so undo has it. Browsers without insertText, such as
         * jsdom, get setRangeText and an input event.
         */
        insert(text, start, end) {
            const t = this;
            const area = t._area;
            const from = start ?? area.selectionStart;
            const to = end ?? area.selectionEnd;
            area.focus();
            area.setSelectionRange(from, to);
            t.noteSelection(from, to);
            const done = typeof document.execCommand === 'function' && document.execCommand('insertText', false, text);
            if (!done || area.value.slice(from, from + text.length) !== text) {
                area.setRangeText(text, from, to, 'end');
                area.dispatchEvent(new Event('input', { bubbles: true }));
            }
        },
        onKeyDown(ev) {
            const t = this;
            const mod = ev.ctrlKey || ev.metaKey;
            const key = ev.key.toLowerCase();
            if (mod && key === 's') {
                ev.preventDefault();
                t.dispatchEvent(new CustomEvent('save'));
                return;
            }
            if (mod && key === 'f') {
                ev.preventDefault();
                t.openFind(false);
                return;
            }
            if (mod && key === 'h') {
                ev.preventDefault();
                t.openFind(true);
                return;
            }
            if (mod && key === 'g') {
                ev.preventDefault();
                t._gotoBar.hidden = false;
                t._gotoInput.value = '';
                t._gotoInput.focus();
                return;
            }
            if (t._area.readOnly || mod || ev.altKey) return;
            if (ev.key === 'Tab') {
                ev.preventDefault();
                t.indent(ev.shiftKey ? -1 : 1);
            } else if (ev.key === 'Enter') {
                ev.preventDefault();
                t.newLine();
            }
        },
        /**
         * Indents (1) or outdents (-1) the lines the selection touches, keeping the same text selected. With only a
         * caret, Tab puts an indent at it.
         */
        indent(direction) {
            const t = this;
            const area = t._area;
            const [start, end] = [area.selectionStart, area.selectionEnd];
            const value = area.value;
            const first = value.lastIndexOf('\n', start - 1) + 1;
            if (direction > 0 && start === end) {
                t.insert(t._indent);
                return;
            }
            let lastEnd = value.indexOf('\n', end > start && value[end - 1] === '\n' ? end - 1 : end);
            if (lastEnd === -1) lastEnd = value.length;
            const block = value.slice(first, lastEnd);
            const unit = t._indent;
            const changed = block.split('\n').map(line => {
                if (direction > 0) return line ? unit + line : line;
                if (line.startsWith('\t')) return line.slice(1);
                const spaces = line.match(/^ */)[0].length;
                return line.slice(Math.min(spaces, unit === '\t' ? 4 : unit.length));
            }).join('\n');
            if (changed === block) return;
            // The selection moves with its text: its start by what changed on its first line, its end by all of it.
            const firstShift = changed.split('\n')[0].length - block.split('\n')[0].length;
            const shift = changed.length - block.length;
            t.insert(changed, first, lastEnd);
            area.setSelectionRange(Math.max(first, start + firstShift), Math.max(first, end + shift));
            t.drawMarks();
        },
        /** A new line that keeps the indent of the one before, with one more after an opening bracket. */
        newLine() {
            const t = this;
            const area = t._area;
            const value = area.value;
            const start = area.selectionStart;
            const lineStart = value.lastIndexOf('\n', start - 1) + 1;
            const before = value.slice(lineStart, start);
            let indent = before.match(/^[ \t]*/)[0];
            if (/[{[(]\s*$/.test(before)) indent += t._indent;
            t.insert(`\n${indent}`);
        },
        /** Marks the line with the caret and the bracket matching the one beside it. */
        drawMarks() {
            const t = this;
            const metrics = t.metrics();
            const area = t._area;
            const value = t._value;
            const caret = area.selectionStart ?? 0;
            const marks = [];
            const { line, start } = lineAt(value, caret);
            const current = document.createElement('div');
            current.className = 'current-line';
            current.style.top = `${line * metrics.line + metrics.pad}px`;
            marks.push(current);
            const at = CLOSERS[value[caret - 1]] || OPENERS[value[caret - 1]] ? caret - 1 : (CLOSERS[value[caret]] || OPENERS[value[caret]] ? caret : -1);
            const match = at === -1 ? -1 : t.matchingBracket(at);
            t._bracket = match === -1 ? null : [at, match];
            if (match !== -1) {
                for (const offset of [at, match]) {
                    const place = lineAt(value, offset);
                    const column = value.slice(place.start, offset).replace(/\t/g, '    ').length;
                    const box = document.createElement('div');
                    box.className = 'bracket';
                    box.dataset.offset = `${offset}`;
                    box.style.top = `${place.line * metrics.line + metrics.pad}px`;
                    box.style.left = `${column * metrics.char + metrics.pad}px`;
                    marks.push(box);
                }
            }
            t._marks.replaceChildren(...marks);
            t._caretLine = line + 1;
            t._caretColumn = caret - start + 1;
            t.drawStatus();
        },
        /** Where the bracket at `at` is closed or opened, or -1. Looks at most 100,000 characters away. */
        matchingBracket(at) {
            const value = this._value;
            const char = value[at];
            const forward = !!OPENERS[char];
            const partner = forward ? OPENERS[char] : CLOSERS[char];
            let depth = 0;
            const limit = 100000;
            for (let step = 0, index = at; step < limit && index >= 0 && index < value.length; step++, index += forward ? 1 : -1) {
                if (value[index] === char) depth++;
                else if (value[index] === partner && --depth === 0) return index;
            }
            return -1;
        },
        drawStatus() {
            const t = this;
            const parts = [];
            if (t._caretLine) parts.push(`Ln ${t._caretLine}, Col ${t._caretColumn}`);
            parts.push(t._indent === '\t' ? 'Tabs' : `Spaces: ${t._indent.length}`);
            if (t._syntax) parts.push(t._syntax);
            if (t._tooLarge) parts.push('Too large to edit');
            t._status.textContent = parts.join(' · ');
        },
        openFind(replace) {
            const t = this;
            t._findBar.hidden = false;
            t._replaceRow.hidden = !replace || t._area.readOnly;
            const selected = t._area.value.slice(t._area.selectionStart, t._area.selectionEnd);
            if (selected && !selected.includes('\n')) t._findInput.value = selected;
            t._findInput.focus();
            t._findInput.select?.();
            t.find({ keep: false });
        },
        closeFind() {
            const t = this;
            t._findBar.hidden = true;
            t._matches = [];
            t._match = -1;
            t._area.focus();
        },
        /** The pattern Find looks for, or null with nothing to find. A regex that doesn't parse finds nothing. */
        pattern() {
            const t = this;
            const text = t._findInput.value;
            if (!text) return null;
            const regex = t._regexToggle.getAttribute('aria-pressed') === 'true';
            const flags = t._caseToggle.getAttribute('aria-pressed') === 'true' ? 'g' : 'gi';
            try {
                return new RegExp(regex ? text : escapeRegex(text), `${flags}m`);
            } catch {
                return undefined;
            }
        },
        /** Finds every match, and selects the one at or after the caret. `keep` stays on the match shown. */
        find({ keep } = {}) {
            const t = this;
            const pattern = t.pattern();
            t._matches = [];
            if (pattern) {
                for (const match of t._value.matchAll(pattern)) {
                    if (match[0] === '') continue;
                    t._matches.push([match.index, match.index + match[0].length]);
                    if (t._matches.length >= MOST_MATCHES) break;
                }
            }
            const caret = keep && t._match >= 0 && t._matchStart !== undefined ? t._matchStart : t._area.selectionStart;
            t._match = t._matches.findIndex(([start]) => start >= caret);
            if (t._match === -1 && t._matches.length) t._match = 0;
            t.drawCount(pattern);
            if (t._match >= 0) t.showMatch(false);
        },
        drawCount(pattern) {
            const t = this;
            if (arguments.length === 0) pattern = t.pattern();
            const total = t._matches.length;
            if (pattern === undefined) t._count.textContent = 'Not a valid pattern';
            else if (!t._findInput.value) t._count.textContent = '';
            else if (!total) t._count.textContent = 'No results';
            else t._count.textContent = `${t._match + 1} of ${total}${total >= MOST_MATCHES ? '+' : ''}`;
        },
        /** Selects the current match and scrolls to it. With `focus`, the text gets the focus, as Enter in Find does not. */
        showMatch(focus) {
            const t = this;
            const [start, end] = t._matches[t._match] || [];
            if (start === undefined) return;
            t._matchStart = start;
            t._area.setSelectionRange(start, end);
            if (focus) t._area.focus();
            t.scrollToOffset(start);
            t.drawMarks();
        },
        nextMatch(step) {
            const t = this;
            if (!t._matches.length) return;
            t._match = (t._match + step + t._matches.length) % t._matches.length;
            t.drawCount();
            t.showMatch(false);
        },
        /** Replaces the selected match, then moves on to the next. */
        replaceOne() {
            const t = this;
            if (t._area.readOnly || t._match < 0) return;
            const [start, end] = t._matches[t._match];
            const pattern = t.pattern();
            const regex = t._regexToggle.getAttribute('aria-pressed') === 'true';
            let replacement = t._replaceInput.value;
            if (regex && pattern) {
                // Matched again where it was found, in the whole text, so lookarounds see what is around it and $1
                // fills in what this match captured.
                const here = new RegExp(pattern.source, `${pattern.flags.replace('g', '')}y`);
                here.lastIndex = start;
                const found = here.exec(t._value);
                // The text changed since it was found: Find looks again rather than replace something else.
                if (!found || found.index + found[0].length !== end) {
                    t.find({ keep: true });
                    return;
                }
                here.lastIndex = start;
                const next = t._value.replace(here, replacement);
                replacement = next.slice(start, next.length - (t._value.length - end));
            }
            t.insert(replacement, start, end);
            t._matchStart = start + replacement.length;
            t._match = 0;
            t.find({ keep: true });
            t._replaceInput.focus();
        },
        /** Replaces every match in one edit, so one undo puts them all back. */
        replaceAll() {
            const t = this;
            const pattern = t.pattern();
            if (t._area.readOnly || !pattern || !t._matches.length) return;
            const regex = t._regexToggle.getAttribute('aria-pressed') === 'true';
            const replacement = t._replaceInput.value;
            // As Find counts them: every match that isn't empty, each with what it captured.
            let count = 0;
            const next = t._value.replace(pattern, (...found) => {
                const match = found[0];
                if (match === '') return match;
                count++;
                return regex ? expandReplacement(replacement, found) : replacement;
            });
            t.insert(next, 0, t._value.length);
            t.find({ keep: false });
            t._count.textContent = `Replaced ${count}`;
        },
        /** Moves the caret to the start of line `number`, counting from 1, and scrolls to it. */
        goToLine(number) {
            const t = this;
            if (!Number.isFinite(number) || number < 1) return;
            const line = Math.min(Math.floor(number), t._lines.length) - 1;
            let offset = 0;
            for (let index = 0; index < line; index++) offset += t._lines[index].length + 1;
            t._area.focus();
            t._area.setSelectionRange(offset, offset);
            t.scrollToOffset(offset);
            t.drawMarks();
        },
        scrollToOffset(offset) {
            const t = this;
            const metrics = t.metrics();
            const { line } = lineAt(t._value, offset);
            const top = line * metrics.line;
            const height = t._scroller.clientHeight || 600;
            if (top < t._scroller.scrollTop || top + metrics.line * 2 > t._scroller.scrollTop + height) {
                t._scroller.scrollTop = Math.max(0, top - height / 3);
            }
            t.onScroll();
        },
        shadowTemplate: `
<style type="text/css">
:host {
display:flex;
flex-direction:column;
min-height:0;
height:100%;
--code-font:var(--font-family-mono, ui-monospace, monospace);
--code-background-color:var(--code-background, var(--color-code-background, #252525));
--code-text:var(--code-color, var(--color-code, #d4d4d4));
background-color:var(--code-background-color);
color:var(--code-text);
border-radius:var(--corners, 4px);
overflow:hidden;
}
.bars {
display:flex;
flex-direction:column;
}
.find-bar, .goto-bar {
display:flex;
flex-direction:column;
gap:4px;
padding:6px;
border-bottom:1px solid color-mix(in srgb, currentColor 20%, transparent);
}
.find-bar[hidden], .goto-bar[hidden], .replace-row[hidden] {
display:none;
}
.row {
display:flex;
gap:4px;
align-items:center;
flex-wrap:wrap;
}
input {
font:inherit;
font-family:var(--code-font);
color:inherit;
background-color:color-mix(in srgb, currentColor 8%, transparent);
border:1px solid color-mix(in srgb, currentColor 30%, transparent);
border-radius:3px;
padding:2px 6px;
min-width:10em;
flex:1 1 12em;
}
button {
font:inherit;
color:inherit;
background:color-mix(in srgb, currentColor 8%, transparent);
border:1px solid color-mix(in srgb, currentColor 25%, transparent);
border-radius:3px;
padding:2px 8px;
cursor:pointer;
}
button[aria-pressed="true"] {
background:color-mix(in srgb, currentColor 30%, transparent);
}
.count {
min-width:6em;
opacity:0.85;
}
.body {
position:relative;
display:flex;
flex:1 1 auto;
min-height:0;
}
.gutter {
flex:0 0 auto;
min-width:3.5em;
overflow:hidden;
position:relative;
font-family:var(--code-font);
font-size:var(--code-font-size, 0.9rem);
line-height:1.5;
text-align:right;
opacity:0.6;
border-right:1px solid color-mix(in srgb, currentColor 15%, transparent);
user-select:none;
}
.gutter-lines {
padding-right:8px;
padding-left:8px;
will-change:transform;
}
.gutter-lines > div {
white-space:pre;
}
.scroller {
position:relative;
flex:1 1 auto;
overflow:auto;
min-width:0;
}
.sizer {
position:relative;
min-width:100%;
min-height:100%;
}
textarea, .layer, .probe, .marks {
font-family:var(--code-font);
font-size:var(--code-font-size, 0.9rem);
line-height:1.5;
tab-size:4;
-moz-tab-size:4;
letter-spacing:0;
font-variant-ligatures:none;
}
textarea {
position:absolute;
inset:0;
box-sizing:border-box;
width:100%;
height:100%;
margin:0;
padding:8px;
border:0;
outline:none;
resize:none;
overflow:hidden;
white-space:pre;
overflow-wrap:normal;
background:transparent;
color:transparent;
caret-color:var(--code-text);
z-index:2;
}
textarea::selection {
background:color-mix(in srgb, var(--color-info, #3a76f0) 45%, transparent);
color:transparent;
}
.layer {
position:absolute;
left:8px;
right:0;
margin:0;
white-space:pre;
pointer-events:none;
z-index:1;
}
.line {
white-space:pre;
}
.marks {
position:absolute;
inset:0;
pointer-events:none;
z-index:0;
}
.current-line {
position:absolute;
left:0;
right:0;
height:1.5em;
background:color-mix(in srgb, currentColor 6%, transparent);
}
.bracket {
position:absolute;
width:1ch;
height:1.5em;
box-sizing:border-box;
border:1px solid color-mix(in srgb, currentColor 60%, transparent);
border-radius:2px;
}
.probe {
position:absolute;
visibility:hidden;
white-space:pre;
}
.status {
padding:2px 8px;
font-size:0.8rem;
opacity:0.8;
border-top:1px solid color-mix(in srgb, currentColor 15%, transparent);
min-height:1.2em;
}
.t-comment { color:var(--code-comment, #9aa58f); font-style:italic; }
.t-string { color:var(--code-string, #ce9178); }
.t-keyword { color:var(--code-keyword, #6cb6ff); }
.t-number { color:var(--code-number, #b5cea8); }
.t-function { color:var(--code-function, #dcdcaa); }
.t-type { color:var(--code-type, #4ec9b0); }
.t-constant { color:var(--code-constant, #4fc1ff); }
.t-variable { color:var(--code-variable, #9cdcfe); }
.t-operator { color:var(--code-operator, #d4d4d4); }
.t-tag { color:var(--code-tag, #6cb6ff); }
.t-attr { color:var(--code-attr, #9cdcfe); }
.t-punct { color:var(--code-punct, #c8c8c8); }
.t-heading { color:var(--code-heading, #6cb6ff); font-weight:bold; }
</style>
<div class="bars">
<div class="find-bar" hidden role="search">
<div class="row">
<input class="find" type="text" aria-label="Find" placeholder="Find" spellcheck="false">
<button type="button" class="case" aria-pressed="false" title="Match case">Aa</button>
<button type="button" class="regex" aria-pressed="false" title="Use a regular expression">.*</button>
<span class="count" role="status" aria-live="polite"></span>
<button type="button" class="prev" title="Previous match (Shift+Enter)">Previous</button>
<button type="button" class="next" title="Next match (Enter)">Next</button>
<button type="button" class="close-find" title="Close (Escape)">Close</button>
</div>
<div class="row replace-row" hidden>
<input class="replace" type="text" aria-label="Replace with" placeholder="Replace with" spellcheck="false">
<button type="button" class="replace-one" title="Replace this match (Enter)">Replace</button>
<button type="button" class="replace-all" title="Replace every match">Replace All</button>
</div>
</div>
<div class="goto-bar" hidden>
<div class="row"><input class="goto" type="number" min="1" aria-label="Go to line" placeholder="Go to line"></div>
</div>
</div>
<div class="body">
<div class="gutter" aria-hidden="true"><div class="gutter-lines"></div></div>
<div class="scroller">
<div class="sizer">
<div class="marks"></div>
<div class="layer" aria-hidden="true"></div>
<textarea spellcheck="false" autocomplete="off" autocapitalize="off" wrap="off" aria-label="File text"></textarea>
<span class="probe" aria-hidden="true">0123456789</span>
</div>
</div>
</div>
<div class="status"></div>
`
    });
}
