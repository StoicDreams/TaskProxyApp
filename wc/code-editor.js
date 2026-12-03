/*
 * The code editor for Files, with no dependencies.
 *
 * The editor keeps the text itself, as lines, with any number of selections, each a caret or a range, and draws
 * the lines in view, the selections and the carets. Typing, IME and the clipboard come through a hidden textarea
 * that is emptied after each input. Undo and redo are its own, so an edit at many carets is one step.
 *
 * Folding hides the lines inside a block: by brackets or indentation, or as a language server gives the ranges
 * (setFoldRanges). A folded block shows as its first line with a marker, and opens when a caret or an edit reaches
 * inside it.
 *
 * Highlighting comes from Rust (services/highlight.rs through webui.proxy.highlight): the document is opened with
 * its text, each edit sends only the lines it replaced, and the lines in view are asked for. Tokens name a class,
 * colored from --code-* variables, and are drawn with textContent, so a file's text never becomes markup.
 *
 * Positions are { line, ch }, both from 0, with ch in UTF-16 units. Columns on screen count a tab to the next
 * multiple of four.
 *
 * A language server (services/lsp.rs), when a language pack covers the file, adds completion, hover, signature help,
 * errors and warnings, go to definition, find references, rename, formatting, Go to Symbol and its own folding
 * ranges. Without one, Go to Symbol reads what the highlighting found.
 *
 * Events: `change` (detail { dirty }) on every edit, `save` on Ctrl+S, `selection` when the carets move, `language`
 * (detail: the server's status, or null) once the file is opened with its server, `navigate` (detail { path, line,
 * ch, endLine, endCh, from }, cancelable) to go to a place, `references` (detail { title, locations, outside }) to
 * list places, and `rename-edits` (detail { files }, cancelable) for a rename's changes to other files.
 */
"use strict"
{
    /** Rows drawn above and below the ones in view, so scrolling a little shows text already drawn. */
    const MARGIN = 40;
    /** Text this long or longer is shown, but not edited. */
    const EDIT_LIMIT = 5 * 1024 * 1024;
    /** The most matches Find counts, so a search for a common letter in a large file stays quick. */
    const MOST_MATCHES = 10000;
    /** Typing within this long, at the same carets, is one step for undo. */
    const GROUP_MS = 600;
    /** A tab is drawn to the next multiple of this many columns. */
    const TAB = 4;
    const OPENERS = { '(': ')', '[': ']', '{': '}' };
    const CLOSERS = { ')': '(', ']': '[', '}': '{' };
    let nextDoc = 0;

    const pos = (line, ch) => ({ line, ch });
    const cmp = (a, b) => a.line - b.line || a.ch - b.ch;
    const same = (a, b) => a.line === b.line && a.ch === b.ch;
    const minPos = (a, b) => cmp(a, b) <= 0 ? a : b;
    const maxPos = (a, b) => cmp(a, b) >= 0 ? a : b;
    const from = sel => minPos(sel.anchor, sel.head);
    const to = sel => maxPos(sel.anchor, sel.head);
    const isEmpty = sel => same(sel.anchor, sel.head);
    const caret = (at, goal) => ({ anchor: at, head: at, goal });
    const wordChar = ch => /[\p{L}\p{N}_$]/u.test(ch);

    /** Tabs, or the most common width of space indents, from the file itself. Four spaces for a file with neither. */
    function detectIndent(lines) {
        let tabs = 0;
        const widths = new Map();
        let previous = 0;
        for (const line of lines.slice(0, 2000)) {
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

    /** The column on screen of `ch` in `line`, counted from `start`, where a wrapped row begins. */
    function columnOf(line, ch, start = 0) {
        let column = 0;
        for (let at = start; at < ch && at < line.length; at++) column = line[at] === '\t' ? column + TAB - (column % TAB) : column + 1;
        return column;
    }
    /** The `ch` nearest column `column` in `line`, or in its part from `start` to `end`, a wrapped row. */
    function chAt(line, column, start = 0, end = line.length) {
        let at = start;
        let current = 0;
        while (at < end) {
            const next = line[at] === '\t' ? current + TAB - (current % TAB) : current + 1;
            if (next > column) return column - current < next - column ? at : at + 1;
            current = next;
            at++;
        }
        return at;
    }
    const lineWidth = line => columnOf(line, line.length);
    /**
     * Where a line wider than `columns` wraps: the start of each row after its first. A row breaks after the last space
     * or tab that fits, or where it's full when none does, and never between the halves of a surrogate pair.
     */
    function wrapPoints(line, columns) {
        const starts = [];
        let start = 0;
        for (;;) {
            let column = 0;
            let at = start;
            while (at < line.length) {
                const next = line[at] === '\t' ? column + TAB - (column % TAB) : column + 1;
                if (next > columns) break;
                column = next;
                at++;
            }
            if (at >= line.length) return starts;
            let end = at;
            for (let back = at; back > start + 1; back--) {
                if (line[back - 1] === ' ' || line[back - 1] === '\t') {
                    end = back;
                    break;
                }
            }
            if (end <= start) end = start + 1;
            if (end - 1 > start && /[\uDC00-\uDFFF]/.test(line[end] || '')) end--;
            starts.push(end);
            start = end;
        }
    }
    /** A line's token runs, cut to its part from `start` to `end`. */
    function runsBetween(runs, start, end) {
        const out = [];
        let at = 0;
        for (const [length, kind] of runs) {
            const a = Math.max(at, start);
            const b = Math.min(at + length, end);
            if (b > a) out.push([b - a, kind]);
            at += length;
            if (at >= end) break;
        }
        return out;
    }
    const indentOf = line => line.match(/^[ \t]*/)[0];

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
            if (index > captures.length && what.length === 2) {
                index = Number(what[0]);
                return index >= 1 && index <= captures.length ? `${captures[index - 1] ?? ''}${what[1]}` : token;
            }
            return index >= 1 && index <= captures.length ? `${captures[index - 1] ?? ''}` : token;
        });
    }

    function escapeRegex(text) {
        return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    }

    /** Markdown from a language server, read as plain text: code fences and their language go, the code stays. */
    function plainMarkdown(text) {
        return `${text ?? ''}`.split('\n').filter(line => !/^\s*(```|~~~)/.test(line)).join('\n').replace(/\n{3,}/g, '\n\n').trim();
    }

    webui.define("app-code-editor", {
        linkCss: false,
        preload: 'icon',
        constructor() {
            const t = this;
            t._scroller = t.template.querySelector('.scroller');
            t._sizer = t.template.querySelector('.sizer');
            t._input = t.template.querySelector('textarea.input');
            t._layer = t.template.querySelector('.layer');
            t._marks = t.template.querySelector('.marks');
            t._cursors = t.template.querySelector('.cursors');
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
            t._wrapButton = t.template.querySelector('button.wrap-toggle');
            t._wrapButton.addEventListener('mousedown', ev => ev.preventDefault());
            t._wrapButton.addEventListener('click', () => {
                t.toggleWrap();
                t.focus();
            });
            t._decorations = t.template.querySelector('.decorations');
            t._ruler = t.template.querySelector('.ruler');
            t._completionBox = t.template.querySelector('.completion');
            t._hoverBox = t.template.querySelector('.hover');
            t._signatureBox = t.template.querySelector('.signature');
            t._renameBox = t.template.querySelector('.rename');
            t._renameInput = t.template.querySelector('input.rename-input');
            t._menu = t.template.querySelector('.menu');
            t._symbolPicker = t.template.querySelector('.symbol-picker');
            t._symbolFilter = t.template.querySelector('input.symbol-filter');
            t._symbolList = t.template.querySelector('.symbol-list');
            t._diagnostics = [];
            t._symbols = [];
            t._lines = [''];
            t._saved = '';
            t._valueCache = '';
            t._sels = [caret(pos(0, 0))];
            t._primary = 0;
            t._folds = [];
            t._foldRanges = null;
            t._undo = [];
            t._redo = [];
            t._tokens = new Map();
            t._version = 0;
            t._docId = '';
            t._path = '';
            t._indent = '    ';
            t._matches = [];
            t._match = -1;
            t._readOnly = false;
            // Long lines wrap unless word wrap was turned off, for every editor at once (Alt+Z or the status bar).
            t._wrap = webui.getData?.('app-editor-wrap') !== false;
            t._onWrap = ev => t.applyWrap(ev.detail);
            t._composing = false;
            t._input.addEventListener('compositionstart', () => { t._composing = true; });
            t._input.addEventListener('compositionend', () => {
                t._composing = false;
                t.takeInput();
            });
            t._input.addEventListener('input', () => { if (!t._composing) t.takeInput(); });
            t._input.addEventListener('keydown', ev => t.onKeyDown(ev));
            t._input.addEventListener('copy', ev => t.onCopy(ev, false));
            t._input.addEventListener('cut', ev => t.onCopy(ev, true));
            t._input.addEventListener('paste', ev => t.onPaste(ev));
            t._input.addEventListener('focus', () => t.classList.add('focused'));
            t._input.addEventListener('blur', () => t.classList.remove('focused'));
            // The textarea's own change event stays inside, since the editor's change carries { dirty }.
            t._input.addEventListener('change', ev => ev.stopPropagation());
            t._scroller.addEventListener('scroll', () => t.onScroll());
            t._scroller.addEventListener('mousedown', ev => t.onMouseDown(ev));
            t._scroller.addEventListener('contextmenu', ev => t.onContextMenu(ev));
            t._gutter.parentElement.addEventListener('mousedown', ev => t.onGutterDown(ev));
            t._scroller.addEventListener('mousemove', ev => t.onHoverMove(ev));
            t._scroller.addEventListener('mouseleave', () => t.hideHover());
            t._completionBox.addEventListener('mousedown', ev => {
                ev.preventDefault();
                const item = ev.target.closest('.item');
                if (item) t.acceptCompletion(Number(item.dataset.index));
            });
            t._ruler.addEventListener('mousedown', ev => {
                const mark = ev.target.closest('.ruler-mark');
                if (!mark) return;
                ev.preventDefault();
                t.goToLine(Number(mark.dataset.line) + 1);
            });
            t._renameInput.addEventListener('keydown', ev => {
                if (ev.key === 'Enter') {
                    ev.preventDefault();
                    t.finishRename();
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    t.closeRename();
                    t.focus();
                }
            });
            t._renameInput.addEventListener('blur', () => t.closeRename());
            t._symbolFilter.addEventListener('input', () => {
                t._symbolSelected = 0;
                t.drawSymbols();
            });
            t._symbolFilter.addEventListener('keydown', ev => {
                const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 10, PageUp: -10 }[ev.key];
                if (step) {
                    ev.preventDefault();
                    t._symbolSelected = Math.max(0, Math.min(t._symbolsShown.length - 1, t._symbolSelected + step));
                    t.drawSymbols();
                } else if (ev.key === 'Enter') {
                    ev.preventDefault();
                    t.chooseSymbol();
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    t.closeSymbols();
                }
            });
            t._symbolList.addEventListener('mousedown', ev => {
                const item = ev.target.closest('.item');
                if (!item) return;
                ev.preventDefault();
                t.chooseSymbol(Number(item.dataset.index));
            });
            t._onDiagnostics = ev => {
                if (!ev.detail?.path || ev.detail.path === t._path) t.loadDiagnostics();
            };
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
                    t.focus();
                } else if (ev.key === 'Escape') {
                    ev.preventDefault();
                    t._gotoBar.hidden = true;
                    t.focus();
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
                t._resize = new ResizeObserver(entries => {
                    // The sample text changes size when a font loads or the text size or theme changes: measure again.
                    const probe = entries.find(entry => entry.target === t._probe);
                    if (probe) {
                        const rect = t._probe.getBoundingClientRect();
                        if (`${rect.width}x${rect.height}` === t._probeSize && entries.length === 1) return;
                        t._metrics = null;
                        t.layoutRows();
                    } else if (t._wrap && t.wrapColumns() !== t._wrapColumns) {
                        t.layoutRows();
                    }
                    t.draw();
                });
                t._resize.observe(t._scroller);
                t._resize.observe(t._probe);
            }
            document.addEventListener('app-lsp-diagnostics', t._onDiagnostics);
            document.addEventListener('app-editor-wrap', t._onWrap);
            t.applyWrap(webui.getData?.('app-editor-wrap') !== false);
            t.draw();
        },
        disconnected() {
            const t = this;
            document.removeEventListener('app-lsp-diagnostics', t._onDiagnostics);
            document.removeEventListener('app-editor-wrap', t._onWrap);
            t.closeLanguage();
            clearTimeout(t._foldTimer);
            clearTimeout(t._completeTimer);
            clearTimeout(t._messageTimer);
            t._resize?.disconnect();
            t._resize = null;
            clearTimeout(t._askTimer);
            t.endDrag?.();
            if (t._docId) {
                const docId = t._docId;
                t.send(() => webui.proxy?.highlight?.close(docId));
            }
            t._docId = '';
        },
        props: {
            /** Whether long lines wrap to the editor's width. */
            wrap: {
                get() { return this._wrap; },
                set(on) { this.applyWrap(!!on); },
            },
            /** The text as edited. Lines end with `\n`. */
            value: {
                get() {
                    const t = this;
                    if (t._valueVersion !== t._version) {
                        t._valueCache = t._lines.join('\n');
                        t._valueVersion = t._version;
                    }
                    return t._valueCache;
                },
                set(text) { this.setValue(text, this._path); },
            },
            /** Whether the text differs from what was last set or marked saved. */
            dirty: {
                get() {
                    const value = this.value;
                    return value.length !== this._saved.length || value !== this._saved;
                },
            },
            readOnly: {
                get() { return this._readOnly; },
                set(on) {
                    this._readOnly = !!on;
                    this._input.readOnly = this._readOnly || !!this._tooLarge;
                    this._replaceRow.hidden = this._input.readOnly;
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
            /** The selections, as `{anchor, head}` positions, the primary one last. */
            selections: {
                get() {
                    const t = this;
                    const list = t._sels.map(sel => ({ anchor: { ...sel.anchor }, head: { ...sel.head } }));
                    const [primary] = list.splice(t._primary, 1);
                    return [...list, primary];
                },
            },
            /** The folded blocks, as `{start, end}` lines: the start line shows, the lines after it to end are hidden. */
            folds: {
                get() { return this._folds.map(fold => ({ ...fold })); },
            },
            /** The file's path, which picks its highlighting and its language. */
            path: {
                get() { return this._path; },
            },
            /** The lines of the text. */
            lines: {
                get() { return this._lines; },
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
            t._lines = value.split('\n');
            t._version++;
            t._saved = saved === undefined ? value : `${saved}`.replace(/\r\n?/g, '\n');
            t._tooLarge = value.length >= EDIT_LIMIT;
            t.readOnly = t._readOnly;
            t._indent = detectIndent(t._lines);
            t._tokens = new Map();
            t._sels = [caret(pos(0, 0))];
            t._primary = 0;
            t._folds = [];
            t._foldRanges = null;
            t._undo = [];
            t._redo = [];
            t._syntax = '';
            t._input.value = '';
            t._serverRanges = null;
            t._message = '';
            t.measureAll();
            t.layoutRows();
            t._scroller.scrollTop = 0;
            t._scroller.scrollLeft = 0;
            t.openHighlight();
            t.openLanguage();
            t.draw();
            if (!t._findBar.hidden) t.find({ keep: true });
            t.drawStatus();
        },
        /** Replaces the whole text as one edit, which Undo takes back, as when AI rewrites the file. */
        setText(text) {
            const t = this;
            const value = `${text ?? ''}`.replace(/\r\n?/g, '\n');
            if (value === t.value) return;
            const last = t._lines.length - 1;
            t.applyEdit([{ from: pos(0, 0), to: pos(last, t._lines[last].length), text: value }], [caret(pos(0, 0))]);
        },
        /**
         * `text` is what is saved now: the text as it was sent to be saved, which can be older than what is in the
         * editor by the time the save finishes. Changes typed since then are still changes.
         */
        markSaved(text = this.value) {
            const t = this;
            t._saved = `${text}`.replace(/\r\n?/g, '\n');
            t.dispatchEvent(new CustomEvent('change', { detail: { dirty: t.dirty } }));
        },
        focus() {
            this._input.focus({ preventScroll: true });
        },

        /* ---- Positions ---- */

        clip(at) {
            const t = this;
            const line = Math.max(0, Math.min(at.line, t._lines.length - 1));
            return pos(line, Math.max(0, Math.min(at.ch, t._lines[line].length)));
        },
        /** The offset of a position in the whole text. */
        offsetOf(at) {
            const t = this;
            let offset = 0;
            for (let line = 0; line < at.line; line++) offset += t._lines[line].length + 1;
            return offset + at.ch;
        },
        /** The position of an offset in the whole text. */
        posOf(offset) {
            const t = this;
            let line = 0;
            while (line < t._lines.length - 1 && offset > t._lines[line].length) {
                offset -= t._lines[line].length + 1;
                line++;
            }
            return pos(line, Math.max(0, Math.min(offset, t._lines[line].length)));
        },
        /** The primary selection's text, or '' with nothing selected. */
        selectedText() {
            const sel = this.primarySelection();
            return isEmpty(sel) ? '' : this.textBetween(from(sel), to(sel));
        },
        textBetween(a, b) {
            const t = this;
            if (a.line === b.line) return t._lines[a.line].slice(a.ch, b.ch);
            return [t._lines[a.line].slice(a.ch), ...t._lines.slice(a.line + 1, b.line), t._lines[b.line].slice(0, b.ch)].join('\n');
        },

        /* ---- Selections ---- */

        /**
         * Sets the selections, the last one primary. Overlapping ones are merged, and a caret inside a folded block
         * opens it.
         */
        setSelections(list, { scroll = true, primary } = {}) {
            const t = this;
            const sels = (list.length ? list : [caret(pos(0, 0))]).map(sel => ({
                anchor: t.clip(sel.anchor ?? sel.head), head: t.clip(sel.head ?? sel.anchor), goal: sel.goal,
            }));
            let primarySel = sels[primary ?? sels.length - 1];
            sels.sort((a, b) => cmp(from(a), from(b)));
            const merged = [];
            for (const sel of sels) {
                const last = merged[merged.length - 1];
                if (last && (cmp(from(sel), to(last)) < 0 || (isEmpty(sel) && isEmpty(last) && same(sel.head, last.head)))) {
                    const start = minPos(from(last), from(sel));
                    const end = maxPos(to(last), to(sel));
                    const forward = cmp(last.anchor, last.head) <= 0;
                    const joined = forward ? { anchor: start, head: end } : { anchor: end, head: start };
                    if (last === primarySel || sel === primarySel) primarySel = joined;
                    merged[merged.length - 1] = joined;
                } else {
                    merged.push(sel);
                }
            }
            t._sels = merged;
            t._primary = Math.max(0, merged.indexOf(primarySel));
            for (const sel of merged) t.unfoldAt(sel.head.line);
            if (scroll) t.reveal(t._sels[t._primary].head);
            t.drawMarks();
            t.dispatchEvent(new CustomEvent('selection'));
        },
        primarySelection() {
            return this._sels[this._primary];
        },
        /** One caret, at the primary one. */
        singleSelection() {
            const t = this;
            t.setSelections([t.primarySelection()]);
        },

        /* ---- Edits ---- */

        /**
         * Where each of `changes` ([{from, to, text}], not overlapping) is once all are made: its start and the end of
         * the text it put, in the order given.
         */
        finalRanges(changes) {
            const order = changes.map((change, index) => ({ change, index })).sort((a, b) => cmp(a.change.from, b.change.from));
            const result = [];
            let lineShift = 0;
            let chLine = -1;
            let chShift = 0;
            for (const { change, index } of order) {
                const start = pos(change.from.line + lineShift, change.from.ch + (change.from.line === chLine ? chShift : 0));
                const end = this.posAfter(start, `${change.text}`);
                result[index] = { from: start, to: end };
                lineShift += end.line - start.line - (change.to.line - change.from.line);
                chShift = end.ch - change.to.ch;
                chLine = change.to.line;
            }
            return result;
        },
        /** Makes `changes`, not overlapping, and returns what undoes them. */
        makeChanges(changes) {
            const t = this;
            const clipped = changes.map(change => ({ from: t.clip(change.from), to: t.clip(change.to), text: `${change.text}` }));
            const finals = t.finalRanges(clipped);
            const inverse = clipped.map((change, index) => ({ ...finals[index], text: t.textBetween(change.from, change.to) }));
            const count = t._lines.length;
            let first = Infinity;
            let lastOld = -1;
            // From the end, so the places of the changes before stay as they are.
            for (const change of [...clipped].sort((a, b) => cmp(b.from, a.from))) {
                const lines = change.text.split('\n');
                const head = t._lines[change.from.line].slice(0, change.from.ch);
                const tail = t._lines[change.to.line].slice(change.to.ch);
                const added = lines.map((line, index) => (index === 0 ? head : '') + line + (index === lines.length - 1 ? tail : ''));
                t._lines.splice(change.from.line, change.to.line - change.from.line + 1, ...added);
                t.shiftDiagnostics(change, lines);
                t.shiftFolds(change.from.line, change.to.line, lines.length - 1 - (change.to.line - change.from.line));
                first = Math.min(first, change.from.line);
                lastOld = Math.max(lastOld, change.to.line);
            }
            const lastNew = lastOld + t._lines.length - count;
            t._version++;
            t._foldRanges = null;
            return { inverse, first, lastOld, lastNew };
        },
        /**
         * Makes `changes` ([{from, to, text}], not overlapping) and sets `after` as the selections. One step for undo,
         * joined with the step before when `group` names the same kind of typing soon after, at the carets it left.
         */
        applyEdit(changes, after, { group = '' } = {}) {
            const t = this;
            if (t._input.readOnly || !changes.length) return;
            const before = t._sels.map(sel => ({ ...sel }));
            const { inverse, first, lastOld, lastNew } = t.makeChanges(changes);
            const now = Date.now();
            const previous = t._undo[t._undo.length - 1];
            const key = list => JSON.stringify(list.map(sel => sel.head));
            if (group && previous?.group === group && now - previous.at < GROUP_MS && previous.afterKey === key(before)) {
                previous.edits.push({ changes, inverse });
                previous.after = after;
                previous.at = now;
                previous.afterKey = key(after);
            } else {
                t._undo.push({ edits: [{ changes, inverse }], before, after, group, at: now, afterKey: key(after) });
                if (t._undo.length > 500) t._undo.shift();
            }
            t._redo = [];
            t.afterEdit(first, lastOld, lastNew);
            t.setSelections(after);
        },
        /** After lines `first` to `lastOld` became `first` to `lastNew`: Rust, the tokens, the size and listeners. */
        afterEdit(first, lastOld, lastNew) {
            const t = this;
            // The selections are set after the edit; until then they stay inside the text.
            t._sels = t._sels.map(sel => ({ ...sel, anchor: t.clip(sel.anchor), head: t.clip(sel.head) }));
            for (const line of [...t._tokens.keys()]) if (line >= first) t._tokens.delete(line);
            if (t._docId && webui.proxy?.highlight) {
                const docId = t._docId;
                const lines = t._lines.slice(first, lastNew + 1);
                t.send(() => webui.proxy.highlight.edit(docId, first, lastOld + 1, lines)).then(sent => {
                    // Rust no longer has the text as it is here, so its tokens would split the lines wrongly.
                    if (sent === false && docId === t._docId) t.stopHighlight();
                });
            }
            t.lspChange(first, lastOld, lastNew);
            t.measureAll();
            t.layoutRows();
            t.draw();
            if (!t._findBar.hidden) t.find({ keep: true });
            t.drawStatus();
            t.dispatchEvent(new CustomEvent('change', { detail: { dirty: t.dirty, from: first } }));
        },
        /** Makes the changes of an undo or redo step, one edit at a time, as they were made. */
        replay(list) {
            const t = this;
            if (t._input.readOnly) return;
            for (const changes of list) {
                    const { first, lastOld, lastNew } = t.makeChanges(changes);
                    t.afterEdit(first, lastOld, lastNew);
            }
        },
        undo() {
            const t = this;
            const step = t._undo.pop();
            if (!step || t._input.readOnly) return;
            t._redo.push(step);
            t.replay([...step.edits].reverse().map(edit => edit.inverse));
            t.setSelections(step.before);
        },
        redo() {
            const t = this;
            const step = t._redo.pop();
            if (!step || t._input.readOnly) return;
            t._undo.push(step);
            t.replay(step.edits.map(edit => edit.changes));
            t.setSelections(step.after);
        },
        /** Replaces each selection with `texts[i]`, or all with one text, and puts each caret after what it put. */
        replaceSelections(texts, group = 'type') {
            const t = this;
            const changes = t._sels.map((sel, index) => ({ from: from(sel), to: to(sel), text: Array.isArray(texts) ? texts[index] ?? '' : texts }));
            const finals = t.finalRanges(changes);
            t.applyEdit(changes, finals.map(range => caret(range.to)), { group });
        },
        /** What came in through the hidden textarea: typed text, or a composition once it ends. */
        takeInput() {
            const t = this;
            const text = t._input.value;
            t._input.value = '';
            if (!text || t._input.readOnly) return;
            t.typeText(text.replace(/\r\n?/g, '\n'));
        },
        /** Types `text` at every caret. A closing bracket typed before the same one moves past it. */
        typeText(text) {
            const t = this;
            if (text.length === 1 && CLOSERS[text] && t._sels.every(sel => isEmpty(sel) && t._lines[sel.head.line][sel.head.ch] === text)) {
                t.setSelections(t._sels.map(sel => caret(pos(sel.head.line, sel.head.ch + 1))));
                if (text === ')') t.closeSignature();
                return;
            }
            t.replaceSelections(text, /\s/.test(text) ? 'space' : 'type');
            t.afterTyping(text);
        },
        /** Deletes the selections, or with carets, what `unit` reaches before (-1) or after (1) each. */
        deleteAt(direction, unit = 'char') {
            const t = this;
            const ranges = t._sels.map(sel => {
                if (!isEmpty(sel)) return { from: from(sel), to: to(sel) };
                const target = t.moved(sel.head, direction, unit);
                return direction < 0 ? { from: target, to: sel.head } : { from: sel.head, to: target };
            }).sort((a, b) => cmp(a.from, b.from));
            // Ranges that reach into each other, as words deleted at two carets in one word, are deleted as one.
            const merged = [];
            for (const range of ranges) {
                const last = merged[merged.length - 1];
                if (last && cmp(range.from, last.to) < 0) last.to = maxPos(last.to, range.to);
                else merged.push({ ...range });
            }
            const changes = merged.map(range => ({ ...range, text: '' }));
            if (!changes.some(change => !same(change.from, change.to))) return;
            t.applyEdit(changes, t.finalRanges(changes).map(range => caret(range.from)), { group: direction < 0 ? 'delete-back' : 'delete' });
            if (t._completion) t.filterCompletion();
        },
        /** A new line at each caret, keeping the line's indent, with one more after an opening bracket. */
        newLine() {
            const t = this;
            const texts = t._sels.map(sel => {
                const start = from(sel);
                const before = t._lines[start.line].slice(0, start.ch);
                let indent = indentOf(before);
                if (/[{[(]\s*$/.test(before)) indent += t._indent;
                return `\n${indent}`;
            });
            t.replaceSelections(texts, 'newline');
        },
        /**
         * Indents (1) or outdents (-1) the lines the selections touch, keeping the same text selected. With only
         * carets, Tab puts an indent at each.
         */
        indent(direction) {
            const t = this;
            if (direction > 0 && t._sels.every(sel => isEmpty(sel))) {
                t.replaceSelections(t._indent, 'indent');
                return;
            }
            const lines = new Set();
            for (const sel of t._sels) {
                const end = to(sel).ch === 0 && to(sel).line > from(sel).line ? to(sel).line - 1 : to(sel).line;
                for (let line = from(sel).line; line <= end; line++) lines.add(line);
            }
            const changes = [];
            const shift = new Map();
            for (const line of lines) {
                const text = t._lines[line];
                if (direction > 0) {
                    if (!text) continue;
                    changes.push({ from: pos(line, 0), to: pos(line, 0), text: t._indent });
                    shift.set(line, t._indent.length);
                } else {
                    const spaces = text.startsWith('\t') ? 1 : Math.min(indentOf(text).replace(/\t/g, '').length, t._indent === '\t' ? TAB : t._indent.length);
                    if (!spaces) continue;
                    changes.push({ from: pos(line, 0), to: pos(line, spaces), text: '' });
                    shift.set(line, -spaces);
                }
            }
            if (!changes.length) return;
            const move = at => pos(at.line, Math.max(0, at.ch + (shift.get(at.line) || 0) * (at.ch > 0 || direction > 0 ? 1 : 0)));
            t.applyEdit(changes, t._sels.map(sel => ({ anchor: move(sel.anchor), head: move(sel.head) })), { group: '' });
        },

        /* ---- Moving ---- */

        /** Where moving from `at` by `unit` in `direction` lands. */
        moved(at, direction, unit) {
            const t = this;
            const line = t._lines[at.line];
            if (unit === 'char') {
                if (direction < 0) return at.ch > 0 ? pos(at.line, at.ch - 1) : at.line > 0 ? pos(at.line - 1, t._lines[at.line - 1].length) : at;
                return at.ch < line.length ? pos(at.line, at.ch + 1) : at.line < t._lines.length - 1 ? pos(at.line + 1, 0) : at;
            }
            if (unit === 'word') {
                if (direction < 0) {
                    if (at.ch === 0) return t.moved(at, -1, 'char');
                    let ch = at.ch;
                    while (ch > 0 && /\s/.test(line[ch - 1])) ch--;
                    const kind = wordChar(line[ch - 1] || '');
                    while (ch > 0 && !/\s/.test(line[ch - 1]) && wordChar(line[ch - 1]) === kind) ch--;
                    return pos(at.line, ch);
                }
                if (at.ch === line.length) return t.moved(at, 1, 'char');
                let ch = at.ch;
                while (ch < line.length && /\s/.test(line[ch])) ch++;
                const kind = wordChar(line[ch] || '');
                while (ch < line.length && !/\s/.test(line[ch]) && wordChar(line[ch]) === kind) ch++;
                return pos(at.line, ch);
            }
            if (unit === 'line') {
                const indent = indentOf(line).length;
                if (direction < 0) return pos(at.line, at.ch === indent ? 0 : indent);
                return pos(at.line, line.length);
            }
            if (unit === 'doc') return direction < 0 ? pos(0, 0) : pos(t._lines.length - 1, t._lines[t._lines.length - 1].length);
            return at;
        },
        /** The position `rows` rows up (-) or down (+) from `sel`'s head, keeping its column, past folded blocks. */
        movedVertically(sel, rows) {
            const t = this;
            const goal = sel.goal ?? t.spot(sel.head).column;
            const row = t.rowOfPos(sel.head) + rows;
            if (row < 0) return { at: pos(0, 0), goal };
            if (row >= t.rowCount()) {
                const last = t._lines.length - 1;
                return { at: pos(last, t._lines[last].length), goal };
            }
            return { at: t.posInRow(row, goal), goal };
        },
        /** Moves each selection, or extends it with `extend`. */
        move(direction, unit, extend) {
            const t = this;
            t.closeCompletion();
            t.hideHover();
            const next = t._sels.map(sel => {
                if (unit === 'row' || unit === 'page') {
                    const rows = unit === 'page' ? direction * t.pageRows() : direction;
                    const { at, goal } = t.movedVertically(sel, rows);
                    return { anchor: extend ? sel.anchor : at, head: at, goal };
                }
                if (!extend && !isEmpty(sel) && unit === 'char') {
                    const at = direction < 0 ? from(sel) : to(sel);
                    return caret(at);
                }
                const at = t.moved(sel.head, direction, unit);
                return { anchor: extend ? sel.anchor : at, head: at };
            });
            t.setSelections(next, { primary: t._primary });
        },
        pageRows() {
            const t = this;
            return Math.max(1, Math.floor((t._scroller.clientHeight || 600) / t.metrics().line) - 1);
        },
        selectAll() {
            const t = this;
            const last = t._lines.length - 1;
            t.setSelections([{ anchor: pos(0, 0), head: pos(last, t._lines[last].length) }], { scroll: false });
        },
        /** The word at `at`, as a range, or null outside one. */
        wordAt(at) {
            const t = this;
            const line = t._lines[at.line];
            let start = at.ch;
            let end = at.ch;
            while (start > 0 && wordChar(line[start - 1])) start--;
            while (end < line.length && wordChar(line[end])) end++;
            return start === end ? null : { anchor: pos(at.line, start), head: pos(at.line, end) };
        },
        /**
         * Ctrl+D: selects the word at a caret, or adds a selection at the next match of the primary selection,
         * wrapping round to the start.
         */
        addNextMatch() {
            const t = this;
            const primary = t.primarySelection();
            if (isEmpty(primary)) {
                const word = t.wordAt(primary.head);
                if (!word) return;
                const list = t._sels.map(sel => sel === primary ? word : sel);
                t.setSelections(list, { primary: t._primary });
                return;
            }
            const text = t.textBetween(from(primary), to(primary));
            const value = t.value;
            const taken = new Set(t._sels.map(sel => t.offsetOf(from(sel))));
            // The next match after the primary selection that isn't selected yet, wrapping round to the start once.
            const after = t.offsetOf(to(primary));
            let start = value.indexOf(text, after);
            while (start !== -1 && taken.has(start)) start = value.indexOf(text, start + 1);
            if (start === -1) {
                start = value.indexOf(text);
                while (start !== -1 && start < after && taken.has(start)) start = value.indexOf(text, start + 1);
                if (start >= after) start = -1;
            }
            if (start === -1 || taken.has(start)) return;
            t.setSelections([...t._sels, { anchor: t.posOf(start), head: t.posOf(start + text.length) }]);
        },
        /** Ctrl+Shift+L: a selection at every match of the primary selection, or of the word at the caret. */
        selectAllMatches() {
            const t = this;
            let primary = t.primarySelection();
            if (isEmpty(primary)) primary = t.wordAt(primary.head);
            if (!primary) return;
            const text = t.textBetween(from(primary), to(primary));
            if (!text) return;
            const value = t.value;
            const list = [];
            for (let start = value.indexOf(text); start !== -1 && list.length < MOST_MATCHES; start = value.indexOf(text, start + text.length)) {
                list.push({ anchor: t.posOf(start), head: t.posOf(start + text.length) });
            }
            t.setSelections(list, { scroll: false });
        },
        /** Ctrl+Alt+Up and Down: a caret added on the row above or below each, at the same column. */
        addCursorVertically(direction) {
            const t = this;
            const added = t._sels.map(sel => {
                const { at, goal } = t.movedVertically(caret(sel.head, sel.goal), direction);
                return caret(at, goal);
            });
            // The new caret furthest in that direction becomes the primary one, so pressing again keeps going.
            const edge = direction < 0 ? 0 : added.length - 1;
            const ordered = [...t._sels, ...added.filter((_, index) => index !== edge), added[edge]];
            t.setSelections(ordered);
        },
        /** A column selection from `anchor` to `head`: a range on each row between them, at the same columns. */
        selectColumns(anchor, head) {
            const t = this;
            const startColumn = columnOf(t._lines[anchor.line], anchor.ch);
            const endColumn = columnOf(t._lines[head.line], head.ch);
            const step = head.line >= anchor.line ? 1 : -1;
            const list = [];
            for (let line = anchor.line; ; line += step) {
                if (t.isHidden(line)) {
                    if (line === head.line) break;
                    continue;
                }
                const text = t._lines[line];
                list.push({ anchor: pos(line, chAt(text, startColumn)), head: pos(line, chAt(text, endColumn)) });
                if (line === head.line) break;
            }
            t.setSelections(list);
        },

        /* ---- Keys ---- */

        onKeyDown(ev) {
            const t = this;
            if (t._composing || ev.isComposing) return;
            const mod = ev.ctrlKey || ev.metaKey;
            const key = ev.key;
            const lower = key.length === 1 ? key.toLowerCase() : key;
            const handle = action => {
                ev.preventDefault();
                action();
            };
            // Ctrl+K starts a chord: Ctrl+K Ctrl+0 folds all, Ctrl+K Ctrl+J unfolds all.
            if (t._chord) {
                t._chord = false;
                if (mod && lower === '0') return handle(() => t.foldAll());
                if (mod && lower === 'j') return handle(() => t.unfoldAll());
            }
            if (mod && !ev.shiftKey && lower === 'k') return handle(() => { t._chord = true; });
            const ide = t.keyAction?.(ev);
            if (ide) return handle(ide);
            if (mod && !ev.shiftKey && lower === 's') return handle(() => t.dispatchEvent(new CustomEvent('save')));
            if (mod && !ev.shiftKey && lower === 'f') return handle(() => t.openFind(false));
            if (mod && !ev.shiftKey && lower === 'h') return handle(() => t.openFind(true));
            if (mod && !ev.shiftKey && lower === 'g') return handle(() => {
                t._gotoBar.hidden = false;
                t._gotoInput.value = '';
                t._gotoInput.focus();
            });
            if (mod && !ev.shiftKey && lower === 'a') return handle(() => t.selectAll());
            if (mod && !ev.shiftKey && lower === 'z') return handle(() => t.undo());
            if (mod && ((ev.shiftKey && lower === 'z') || lower === 'y')) return handle(() => t.redo());
            if (mod && !ev.shiftKey && lower === 'd') return handle(() => t.addNextMatch());
            if (mod && ev.shiftKey && lower === 'l') return handle(() => t.selectAllMatches());
            if (mod && ev.shiftKey && (key === '[' || key === '{')) return handle(() => t.foldAtCarets());
            if (mod && ev.shiftKey && (key === ']' || key === '}')) return handle(() => t.unfoldAtCarets());
            if (mod && ev.altKey && (key === 'ArrowUp' || key === 'ArrowDown')) return handle(() => t.addCursorVertically(key === 'ArrowUp' ? -1 : 1));
            if (ev.altKey && !mod && !ev.shiftKey && ev.code === 'KeyZ') return handle(() => t.toggleWrap());
            // Alt+Left and Alt+Right go back and forward between places, which the page showing the editor does.
            if (ev.altKey && !mod && !ev.shiftKey && (key === 'ArrowLeft' || key === 'ArrowRight')) return;
            const unit = mod ? 'word' : 'char';
            switch (key) {
                case 'ArrowLeft': return handle(() => t.move(-1, unit, ev.shiftKey));
                case 'ArrowRight': return handle(() => t.move(1, unit, ev.shiftKey));
                case 'ArrowUp': if (!mod) return handle(() => t.move(-1, 'row', ev.shiftKey)); break;
                case 'ArrowDown': if (!mod) return handle(() => t.move(1, 'row', ev.shiftKey)); break;
                case 'PageUp': return handle(() => t.move(-1, 'page', ev.shiftKey));
                case 'PageDown': return handle(() => t.move(1, 'page', ev.shiftKey));
                case 'Home': return handle(() => t.move(-1, mod ? 'doc' : 'line', ev.shiftKey));
                case 'End': return handle(() => t.move(1, mod ? 'doc' : 'line', ev.shiftKey));
                case 'Escape':
                    if (t._sels.length > 1) return handle(() => t.singleSelection());
                    if (!isEmpty(t.primarySelection())) return handle(() => t.setSelections([caret(t.primarySelection().head)]));
                    return;
            }
            if (t._input.readOnly) return;
            switch (key) {
                case 'Backspace': return handle(() => t.deleteAt(-1, mod ? 'word' : 'char'));
                case 'Delete': return handle(() => t.deleteAt(1, mod ? 'word' : 'char'));
                case 'Enter': if (!mod && !ev.altKey) return handle(() => t.newLine()); break;
                case 'Tab': if (!mod && !ev.altKey) return handle(() => t.indent(ev.shiftKey ? -1 : 1)); break;
            }
        },
        /** The selected text of every selection, one per line; with only carets, their whole lines. */
        copiedText() {
            const t = this;
            if (t._sels.every(sel => isEmpty(sel))) {
                const lines = [...new Set(t._sels.map(sel => sel.head.line))].map(line => t._lines[line]);
                return { text: `${lines.join('\n')}\n`, wholeLines: true };
            }
            return { text: t._sels.map(sel => t.textBetween(from(sel), to(sel))).join('\n'), wholeLines: false };
        },
        onCopy(ev, cut) {
            const t = this;
            ev.preventDefault();
            const { text, wholeLines } = t.copiedText();
            ev.clipboardData?.setData('text/plain', text);
            t._copied = { text, count: t._sels.length, wholeLines };
            if (!cut || t._input.readOnly) return;
            if (wholeLines) {
                const lines = [...new Set(t._sels.map(sel => sel.head.line))].sort((a, b) => a - b);
                const last = t._lines.length - 1;
                const changes = lines.map(line => line < last
                    ? { from: pos(line, 0), to: pos(line + 1, 0), text: '' }
                    : { from: pos(Math.max(0, line - 1), line > 0 ? t._lines[line - 1].length : 0), to: pos(line, t._lines[line].length), text: '' });
                // A cut of the last line, which takes the line break before it, can reach the one cut before it.
                const merged = [];
                for (const change of changes) {
                    const previous = merged[merged.length - 1];
                    if (previous && cmp(change.from, previous.to) < 0) previous.to = maxPos(previous.to, change.to);
                    else merged.push(change);
                }
                t.applyEdit(merged, t.finalRanges(merged).map(range => caret(pos(range.from.line, 0))), { group: '' });
            } else {
                t.replaceSelections('', '');
            }
        },
        onPaste(ev) {
            const t = this;
            ev.preventDefault();
            if (t._input.readOnly) return;
            const text = (ev.clipboardData?.getData('text/plain') ?? '').replace(/\r\n?/g, '\n');
            t.paste(text);
        },
        /** Pastes `text`: one line of it at each caret when it has as many lines as there are carets. */
        paste(text) {
            const t = this;
            if (!text) return;
            const parts = text.split('\n');
            const copiedHere = t._copied?.text === text;
            if (t._sels.length > 1 && parts.length === t._sels.length && !(copiedHere && t._copied.wholeLines)) {
                t.replaceSelections(parts, '');
                return;
            }
            if (copiedHere && t._copied.wholeLines && t._sels.every(sel => isEmpty(sel))) {
                // Whole lines copied with no selection go in above the caret's line, as editors do.
                const lines = [...new Set(t._sels.map(sel => sel.head.line))];
                const changes = lines.map(line => ({ from: pos(line, 0), to: pos(line, 0), text }));
                const finals = t.finalRanges(changes);
                const moved = new Map(lines.map((line, index) => [line, finals[index].to.line]));
                t.applyEdit(changes, t._sels.map(sel => caret(pos(moved.get(sel.head.line), sel.head.ch))), { group: '' });
                return;
            }
            t.replaceSelections(text, '');
        },

        /* ---- Mouse ---- */

        /** The position at a point on the screen. */
        positionAt(x, y) {
            const t = this;
            // An event made without a point, such as one dispatched by a script, counts as the top left.
            x = Number.isFinite(x) ? x : 0;
            y = Number.isFinite(y) ? y : 0;
            const box = t._sizer.getBoundingClientRect();
            const metrics = t.metrics();
            const row = Math.max(0, Math.min(t.rowCount() - 1, Math.floor((y - box.top - metrics.pad) / metrics.line)));
            const column = Math.max(0, Math.round((x - box.left - metrics.pad) / metrics.char));
            return t.posInRow(row, column);
        },
        onMouseDown(ev) {
            const t = this;
            if (ev.target.closest?.('.popup')) return;
            t.closePopups();
            if (ev.button !== 0) return;
            if (ev.target.closest?.('.fold-mark')) {
                ev.preventDefault();
                t.unfold(Number(ev.target.closest('.fold-mark').dataset.line));
                return;
            }
            ev.preventDefault();
            // A drag whose button was let go where no mouseup reached the page, such as outside the window, ends here.
            t.endDrag?.();
            t.focus();
            const at = t.positionAt(ev.clientX, ev.clientY);
            const column = ev.altKey && ev.shiftKey;
            const add = ev.altKey && !ev.shiftKey;
            let anchor = at;
            if (ev.detail === 2) {
                const word = t.wordAt(at) || caret(at);
                t.setSelections(add ? [...t._sels, word] : [word]);
                anchor = word.anchor;
            } else if (ev.detail >= 3) {
                const line = { anchor: pos(at.line, 0), head: at.line < t._lines.length - 1 ? pos(at.line + 1, 0) : pos(at.line, t._lines[at.line].length) };
                t.setSelections([line]);
                return;
            } else if (column) {
                anchor = t.primarySelection().head;
                t.selectColumns(anchor, at);
            } else if (ev.shiftKey) {
                anchor = t.primarySelection().anchor;
                const list = t._sels.slice();
                list[t._primary] = { anchor, head: at };
                t.setSelections(list, { primary: t._primary });
            } else if (add) {
                t.setSelections([...t._sels, caret(at)]);
            } else {
                t.setSelections([caret(at)]);
            }
            const keep = add ? t._sels.filter((_, index) => index !== t._primary) : [];
            const moveTo = event => {
                // The button is no longer down: its mouseup went somewhere the page didn't see, so the drag is over
                // rather than selecting wherever the mouse goes.
                if (!(event.buttons & 1)) {
                    t.endDrag?.();
                    return;
                }
                const head = t.positionAt(event.clientX, event.clientY);
                if (column) t.selectColumns(anchor, head);
                else t.setSelections([...keep, { anchor, head }]);
            };
            const up = () => t.endDrag();
            t.endDrag = () => {
                document.removeEventListener('mousemove', moveTo);
                document.removeEventListener('mouseup', up);
                window.removeEventListener('blur', up);
                t.endDrag = null;
            };
            document.addEventListener('mousemove', moveTo);
            document.addEventListener('mouseup', up);
            window.addEventListener('blur', up);
        },
        onContextMenu(ev) {
            const t = this;
            ev.preventDefault();
            const at = t.positionAt(ev.clientX, ev.clientY);
            // A click inside a selection keeps it, as the menu's Cut and Copy act on it.
            if (!t._sels.some(sel => cmp(from(sel), at) <= 0 && cmp(at, to(sel)) <= 0)) t.setSelections([caret(at)]);
            t.focus();
            t.openMenu(ev.clientX, ev.clientY);
        },
        onGutterDown(ev) {
            const t = this;
            const marker = ev.target.closest?.('[data-fold]');
            if (!marker) return;
            ev.preventDefault();
            const line = Number(marker.dataset.fold);
            if (t._folds.some(fold => fold.start === line)) t.unfold(line);
            else t.fold(line);
        },

        /* ---- Folding ---- */

        /** The ranges that can fold, as a language server gave them, or found from brackets and indentation. */
        setFoldRanges(ranges) {
            const t = this;
            t._serverRanges = Array.isArray(ranges) ? ranges.filter(range => range.end > range.start) : null;
            t._foldRanges = null;
            t.drawGutter();
        },
        /** Where a block starting at `line` ends, or -1 when nothing folds there. */
        foldEnd(line) {
            const t = this;
            if (t._serverRanges) {
                const range = t._serverRanges.find(item => item.start === line);
                return range ? Math.min(range.end, t._lines.length - 1) : -1;
            }
            t._foldRanges ??= new Map();
            if (t._foldRanges.has(line)) return t._foldRanges.get(line);
            const end = t.findFoldEnd(line);
            t._foldRanges.set(line, end);
            return end;
        },
        findFoldEnd(line) {
            const t = this;
            const text = t._lines[line];
            const trimmed = text.trimEnd();
            const last = trimmed[trimmed.length - 1];
            if (OPENERS[last]) {
                // The bracket that closes the one ending this line. The closing line stays in view when it starts
                // with the closing bracket.
                let depth = 0;
                for (let at = line; at < t._lines.length && at < line + 20000; at++) {
                    const row = t._lines[at];
                    for (let ch = at === line ? trimmed.length - 1 : 0; ch < row.length; ch++) {
                        if (row[ch] === last) depth++;
                        else if (row[ch] === OPENERS[last] && --depth === 0) {
                            if (at === line) return -1;
                            return row.trimStart().startsWith(OPENERS[last]) ? at - 1 : at;
                        }
                    }
                }
                return -1;
            }
            // By indentation: the lines after it indented further, leaving out blank lines at the end.
            if (!text.trim()) return -1;
            const indent = columnOf(text, indentOf(text).length);
            let end = -1;
            for (let at = line + 1; at < t._lines.length; at++) {
                const row = t._lines[at];
                if (!row.trim()) continue;
                if (columnOf(row, indentOf(row).length) <= indent) break;
                end = at;
            }
            return end;
        },
        fold(line) {
            const t = this;
            const end = t.foldEnd(line);
            if (end <= line || t._folds.some(fold => fold.start === line)) return false;
            t._folds = [...t._folds.filter(fold => !(fold.start > line && fold.end <= end)), { start: line, end }].sort((a, b) => a.start - b.start);
            // Carets inside go to the line that stays.
            t._sels = t._sels.map(sel => sel.head.line > line && sel.head.line <= end ? caret(pos(line, t._lines[line].length)) : sel);
            t.layoutRows();
            t.draw();
            return true;
        },
        unfold(line) {
            const t = this;
            const before = t._folds.length;
            t._folds = t._folds.filter(fold => fold.start !== line);
            if (t._folds.length === before) return false;
            t.layoutRows();
            t.draw();
            return true;
        },
        /** Opens any folded block hiding `line`. */
        unfoldAt(line) {
            const t = this;
            const hiding = t._folds.filter(fold => line > fold.start && line <= fold.end);
            if (!hiding.length) return;
            t._folds = t._folds.filter(fold => !hiding.includes(fold));
            t.layoutRows();
        },
        /** Folds the innermost block holding each caret. */
        foldAtCarets() {
            const t = this;
            for (const sel of t._sels) {
                for (let line = sel.head.line; line >= 0; line--) {
                    const end = t.foldEnd(line);
                    if (end >= sel.head.line && end > line && !t._folds.some(fold => fold.start === line)) {
                        t.fold(line);
                        break;
                    }
                }
            }
        },
        unfoldAtCarets() {
            const t = this;
            for (const sel of t._sels) {
                const holding = t._folds.filter(fold => fold.start <= sel.head.line && sel.head.line <= fold.end);
                holding.forEach(fold => t.unfold(fold.start));
            }
        },
        foldAll() {
            const t = this;
            const folds = [];
            for (let line = 0; line < t._lines.length; line++) {
                if (folds.some(fold => line > fold.start && line <= fold.end)) continue;
                const end = t.foldEnd(line);
                if (end > line) folds.push({ start: line, end });
            }
            t._folds = folds;
            t._sels = t._sels.map(sel => {
                const fold = folds.find(item => sel.head.line > item.start && sel.head.line <= item.end);
                return fold ? caret(pos(fold.start, t._lines[fold.start].length)) : sel;
            });
            t.layoutRows();
            t.draw();
        },
        unfoldAll() {
            const t = this;
            t._folds = [];
            t.layoutRows();
            t.draw();
        },
        /** Lines `first` to `last` were replaced by lines that end `delta` lines later: folds after move, folds touched open. */
        shiftFolds(first, last, delta) {
            const t = this;
            if (!t._folds.length) return;
            t._folds = t._folds
                .filter(fold => fold.end < first || fold.start > last)
                .map(fold => fold.start > last ? { start: fold.start + delta, end: fold.end + delta } : fold);
        },
        isHidden(line) {
            return this._folds.some(fold => line > fold.start && line <= fold.end);
        },
        /**
         * The rows shown, when any lines are folded or wrapped: `_rowLine` and `_rowStart` give each row's line and
         * where in it the row begins, and `_lineRow` each line's first row (a folded line, the row of the line it's
         * folded into). Without either, a row is a line.
         */
        layoutRows() {
            const t = this;
            const columns = t.wrapColumns();
            t._wrapColumns = columns;
            if (!t._folds.length && !columns) {
                t._rowLine = null;
                t._rowStart = null;
                t._lineRow = null;
            } else {
                const rowLine = [];
                const rowStart = [];
                const lineRow = new Int32Array(t._lines.length);
                let fold = 0;
                for (let line = 0; line < t._lines.length; line++) {
                    while (fold < t._folds.length && t._folds[fold].end < line) fold++;
                    if (t._folds[fold] && line > t._folds[fold].start && line <= t._folds[fold].end) {
                        lineRow[line] = Math.max(0, rowLine.length - 1);
                        continue;
                    }
                    lineRow[line] = rowLine.length;
                    rowLine.push(line);
                    rowStart.push(0);
                    const text = t._lines[line];
                    // A line no longer than a row in characters, without tabs, fits, so most lines skip measuring.
                    if (columns && text.length > columns || (columns && text.includes('\t') && lineWidth(text) > columns)) {
                        for (const start of wrapPoints(text, columns)) {
                            rowLine.push(line);
                            rowStart.push(start);
                        }
                    }
                }
                t._rowLine = rowLine;
                t._rowStart = rowStart;
                t._lineRow = lineRow;
            }
            t.sizeText();
        },
        /** How many columns a row holds when lines wrap, or 0 when they don't (off, or no width yet, as in jsdom). */
        wrapColumns() {
            const t = this;
            if (!t._wrap) return 0;
            const width = t._scroller.clientWidth;
            if (!width) return 0;
            const metrics = t.metrics();
            return Math.max(10, Math.floor((width - metrics.pad * 2) / metrics.char) - 1);
        },
        /** Turns word wrap on or off here, keeping the primary caret in view. */
        applyWrap(on) {
            const t = this;
            t._wrapButton?.setAttribute('aria-pressed', `${on}`);
            const changed = t._wrap !== on;
            if (!changed && (!on || t._wrapColumns === t.wrapColumns())) return;
            t._wrap = on;
            if (on) t._scroller.scrollLeft = 0;
            t.layoutRows();
            t.draw();
            if (changed && t.isConnected) t.reveal(t.primarySelection().head);
        },
        /** Alt+Z and the status bar's Wrap: turns word wrap on or off in every editor, and remembers it. */
        toggleWrap() {
            const on = !this._wrap;
            webui.setData?.('app-editor-wrap', on);
            this.applyWrap(on);
            document.dispatchEvent(new CustomEvent('app-editor-wrap', { detail: on }));
        },
        rowCount() {
            return this._rowLine ? this._rowLine.length : this._lines.length;
        },
        lineOfRow(row) {
            return this._rowLine ? this._rowLine[Math.max(0, Math.min(row, this._rowLine.length - 1))] : row;
        },
        /** Where in its line a row begins. */
        rowStartOf(row) {
            return this._rowStart ? this._rowStart[Math.max(0, Math.min(row, this._rowStart.length - 1))] : 0;
        },
        /** Where in its line a row ends: where the next row of the line begins, or the line's end. */
        rowEndOf(row) {
            const t = this;
            const line = t.lineOfRow(row);
            if (t._rowLine && row + 1 < t._rowLine.length && t._rowLine[row + 1] === line) return t._rowStart[row + 1];
            return (t._lines[line] ?? '').length;
        },
        rowOfLine(line) {
            const t = this;
            if (!t._lineRow) return line;
            return t._lineRow[Math.max(0, Math.min(line, t._lineRow.length - 1))];
        },
        /** The row `at` is drawn on: a place where a line wraps is at the start of the next row. */
        rowOfPos(at) {
            const t = this;
            let row = t.rowOfLine(at.line);
            if (!t._rowLine) return row;
            while (row + 1 < t._rowLine.length && t._rowLine[row + 1] === at.line && t._rowStart[row + 1] <= at.ch) row++;
            return row;
        },
        /** The row `at` is drawn on and its column in that row. */
        spot(at) {
            const t = this;
            const row = t.rowOfPos(at);
            return { row, column: columnOf(t._lines[at.line] ?? '', at.ch, t.rowStartOf(row)) };
        },
        /** The position nearest `column` in `row`, kept in that row when its line wraps after it. */
        posInRow(row, column) {
            const t = this;
            const line = t.lineOfRow(row);
            const text = t._lines[line];
            const start = t.rowStartOf(row);
            const end = t.rowEndOf(row);
            let ch = chAt(text, column, start, end);
            if (end < text.length && ch >= end) ch = Math.max(start, end - 1);
            return pos(line, ch);
        },

        /* ---- Drawing ---- */

        measureAll() {
            const t = this;
            let longest = 0;
            for (const line of t._lines) {
                if (line.length * TAB < longest) continue;
                const width = lineWidth(line);
                if (width > longest) longest = width;
            }
            t._longest = longest;
        },
        /** Sizes the area to the text, so the scroller scrolls it and the layers with it. */
        sizeText() {
            const t = this;
            const metrics = t.metrics();
            t._sizer.style.height = `${t.rowCount() * metrics.line + metrics.pad * 2}px`;
            // Wrapped rows fit the width, so nothing scrolls sideways.
            t._sizer.style.width = t._wrapColumns ? '' : `${(t._longest + 4) * metrics.char + metrics.pad * 2}px`;
        },
        /**
         * The height of a line and width of a character, measured from the sample text once drawn, and again when it
         * changes size. jsdom has no sizes, so it has defaults.
         */
        metrics() {
            const t = this;
            if (t._metrics?.line) return t._metrics;
            const rect = t._probe.getBoundingClientRect?.();
            // Rows are a whole number of pixels, set on every row the editor draws (--code-row). A row's height in
            // em is rounded by the browser's layout, so rows placed by multiplying drifted from the rows drawn, a
            // line or more by a few thousand lines down.
            const line = rect?.height ? Math.round(rect.height) : 0;
            // Measured over 100 characters, so a column far along a line lands where its character is drawn.
            const char = rect?.width ? rect.width / 100 : 0;
            const result = { line: line || 20, char: char || 8, pad: 8 };
            if (line) {
                t._metrics = result;
                t._probeSize = `${rect.width}x${rect.height}`;
                if (t.style.getPropertyValue('--code-row') !== `${line}px`) t.style.setProperty('--code-row', `${line}px`);
            }
            return result;
        },
        /** The rows in view, plus `margin` rows either side. */
        visibleRange(margin = MARGIN) {
            const t = this;
            const metrics = t.metrics();
            const height = t._scroller.clientHeight || 600;
            const first = Math.max(0, Math.floor((t._scroller.scrollTop - metrics.pad) / metrics.line) - margin);
            const last = Math.min(t.rowCount(), Math.ceil((t._scroller.scrollTop + height) / metrics.line) + margin);
            return { first, last };
        },
        onScroll() {
            const t = this;
            t._gutter.style.transform = `translateY(${-t._scroller.scrollTop}px)`;
            const { first, last } = t.visibleRange(0);
            if (!t._drawn || first < t._drawn.first || last > t._drawn.last) t.draw();
        },
        /** Scrolls so `at` is in view. */
        reveal(at) {
            const t = this;
            const metrics = t.metrics();
            const spot = t.spot(at);
            const top = spot.row * metrics.line;
            const height = t._scroller.clientHeight || 600;
            if (top < t._scroller.scrollTop) t._scroller.scrollTop = Math.max(0, top - metrics.line);
            else if (top + metrics.line * 2 > t._scroller.scrollTop + height) t._scroller.scrollTop = Math.max(0, top - height + metrics.line * 3);
            const left = spot.column * metrics.char;
            const width = t._scroller.clientWidth || 800;
            if (left < t._scroller.scrollLeft) t._scroller.scrollLeft = Math.max(0, left - metrics.char * 4);
            else if (left + metrics.char * 4 > t._scroller.scrollLeft + width) t._scroller.scrollLeft = left - width + metrics.char * 8;
            t.onScroll();
        },
        /** Draws the rows in view, with the tokens known for them, the gutter, the selections and the carets. */
        draw() {
            const t = this;
            const metrics = t.metrics();
            const { first, last } = t.visibleRange();
            t._drawn = { first, last };
            const rows = [];
            let missing = false;
            // Lines drawn before with the same text, tokens and fold are kept, so a redraw for scrolling or newly
            // arrived highlighting only builds the lines that changed.
            const drawn = new Map([...t._layer.children].map(el => [el._key, el]));
            for (let row = first; row < last; row++) {
                const index = t.lineOfRow(row);
                const whole = t._lines[index] ?? '';
                // A wrapped line is drawn a row at a time.
                const start = t.rowStartOf(row);
                const end = t.rowEndOf(row);
                const text = start || end < whole.length ? whole.slice(start, end) : whole;
                const lineRuns = t._tokens.get(index);
                if (!lineRuns) missing = true;
                const runs = lineRuns && (start || end < whole.length) ? runsBetween(lineRuns, start, end) : lineRuns;
                const fold = end === whole.length ? t._folds.find(item => item.start === index) : undefined;
                const key = `${index}\u0000${start}\u0000${text}\u0000${runs ? runs.join(';') : '-'}\u0000${fold ? fold.end : ''}`;
                const kept = drawn.get(key);
                if (kept) {
                    drawn.delete(key);
                    rows.push(kept);
                    continue;
                }
                const el = document.createElement('div');
                el.className = start ? 'line continued' : 'line';
                el.dataset.line = `${index + 1}`;
                el._key = key;
                if (runs && runs.length) {
                    let at = 0;
                    for (const [length, kind] of runs) {
                        const piece = text.slice(at, at + length);
                        at += length;
                        if (!kind) {
                            el.append(piece);
                            continue;
                        }
                        const span = document.createElement('span');
                        span.className = `t-${kind}`;
                        span.textContent = piece;
                        el.appendChild(span);
                    }
                    if (at < text.length) el.append(text.slice(at));
                } else {
                    el.textContent = text;
                }
                if (fold) {
                    const mark = document.createElement('span');
                    mark.className = 'fold-mark';
                    mark.dataset.line = `${index}`;
                    mark.textContent = '…';
                    mark.title = `${fold.end - fold.start} folded lines. Click to unfold.`;
                    el.appendChild(mark);
                }
                // An empty line still takes its height.
                if (!text && !fold) el.append('​');
                rows.push(el);
            }
            t._layer.style.top = `${first * metrics.line + metrics.pad}px`;
            t._layer.replaceChildren(...rows);
            t.drawGutter();
            t.drawMarks();
            t.drawDecorations?.();
            if (missing) t.askTokens();
        },
        drawGutter() {
            const t = this;
            const metrics = t.metrics();
            const { first, last } = t._drawn || t.visibleRange();
            const numbers = [];
            for (let row = first; row < last; row++) {
                const line = t.lineOfRow(row);
                const el = document.createElement('div');
                el.className = 'gutter-row';
                // A wrapped line's number and fold toggle are on its first row only.
                if (t.rowStartOf(row)) {
                    numbers.push(el);
                    continue;
                }
                const number = document.createElement('span');
                number.className = 'number';
                number.textContent = `${line + 1}`;
                el.appendChild(number);
                const folded = t._folds.some(fold => fold.start === line);
                if (folded || t.foldEnd(line) > line) {
                    const toggle = webui.create('webui-icon', { icon: 'chevron', class: `fold-toggle${folded ? ' folded' : ''}` });
                    if (!folded) toggle.setAttribute('rotate', '90');
                    toggle.dataset.fold = `${line}`;
                    toggle.setAttribute('title', folded ? 'Unfold' : 'Fold');
                    el.appendChild(toggle);
                }
                numbers.push(el);
            }
            t._gutter.style.paddingTop = `${first * metrics.line + metrics.pad}px`;
            t._gutter.replaceChildren(...numbers);
            t._gutter.style.transform = `translateY(${-t._scroller.scrollTop}px)`;
        },
        /** Draws the selections, the carets, the lines holding them, and the bracket matching the primary caret. */
        drawMarks() {
            const t = this;
            const metrics = t.metrics();
            const { first, last } = t._drawn || t.visibleRange();
            const marks = [];
            const carets = [];
            const box = (row, startColumn, endColumn, className) => {
                const el = document.createElement('div');
                el.className = className;
                el.style.top = `${row * metrics.line + metrics.pad}px`;
                el.style.left = `${startColumn * metrics.char + metrics.pad}px`;
                el.style.width = `${Math.max(0, endColumn - startColumn) * metrics.char}px`;
                return el;
            };
            const headRows = new Set(t._sels.map(sel => t.rowOfPos(sel.head)));
            for (const row of headRows) {
                if (row < first || row >= last) continue;
                const el = document.createElement('div');
                el.className = 'current-line';
                el.style.top = `${row * metrics.line + metrics.pad}px`;
                marks.push(el);
            }
            t._sels.forEach((sel, index) => {
                if (!isEmpty(sel)) {
                    const start = from(sel);
                    const end = to(sel);
                    const firstRow = Math.max(first, t.rowOfPos(start));
                    const lastRow = Math.min(last - 1, t.rowOfPos(end));
                    for (let row = firstRow; row <= lastRow; row++) {
                        const line = t.lineOfRow(row);
                        const text = t._lines[line];
                        const rowStart = t.rowStartOf(row);
                        const rowEnd = t.rowEndOf(row);
                        const startColumn = line === start.line && start.ch >= rowStart ? columnOf(text, start.ch, rowStart) : 0;
                        // A selection going on past a row's end covers it, and the line's end one column more.
                        const endColumn = line === end.line && end.ch <= rowEnd
                            ? columnOf(text, end.ch, rowStart)
                            : columnOf(text, rowEnd, rowStart) + (rowEnd === text.length ? 1 : 0);
                        marks.push(box(row, startColumn, endColumn, 'selection'));
                    }
                }
                const { row, column } = t.spot(sel.head);
                if (row >= first && row < last && !t.isHidden(sel.head.line)) {
                    const el = box(row, column, column, index === t._primary ? 'caret primary' : 'caret');
                    el.dataset.line = `${sel.head.line}`;
                    el.dataset.ch = `${sel.head.ch}`;
                    carets.push(el);
                }
            });
            const primary = t.primarySelection();
            const bracket = t.bracketPair(primary.head);
            t._bracket = bracket;
            if (bracket) {
                for (const at of bracket) {
                    const { row, column } = t.spot(at);
                    if (row < first || row >= last || t.isHidden(at.line)) continue;
                    const el = box(row, column, column + 1, 'bracket');
                    el.dataset.offset = `${t.offsetOf(at)}`;
                    marks.push(el);
                }
            }
            t._marks.replaceChildren(...marks);
            t._cursors.replaceChildren(...carets);
            // The hidden textarea sits at the primary caret, so an IME's window opens beside it.
            const spot = t.spot(primary.head);
            t._input.style.top = `${spot.row * metrics.line + metrics.pad}px`;
            t._input.style.left = `${spot.column * metrics.char + metrics.pad}px`;
            t._caretLine = primary.head.line + 1;
            t._caretColumn = primary.head.ch + 1;
            t.drawStatus();
        },
        /** The bracket beside `at` and the one matching it, or null. Looks at most 100,000 characters away. */
        bracketPair(at) {
            const t = this;
            const line = t._lines[at.line];
            let start = null;
            if (CLOSERS[line[at.ch - 1]] || OPENERS[line[at.ch - 1]]) start = pos(at.line, at.ch - 1);
            else if (CLOSERS[line[at.ch]] || OPENERS[line[at.ch]]) start = pos(at.line, at.ch);
            if (!start) return null;
            const char = t._lines[start.line][start.ch];
            const forward = !!OPENERS[char];
            const partner = forward ? OPENERS[char] : CLOSERS[char];
            let depth = 0;
            let steps = 0;
            for (let lineAt = start.line; lineAt >= 0 && lineAt < t._lines.length; lineAt += forward ? 1 : -1) {
                const text = t._lines[lineAt];
                let ch = lineAt === start.line ? start.ch : forward ? 0 : text.length - 1;
                for (; ch >= 0 && ch < text.length; ch += forward ? 1 : -1) {
                    if (++steps > 100000) return null;
                    if (text[ch] === char) depth++;
                    else if (text[ch] === partner && --depth === 0) return [start, pos(lineAt, ch)];
                }
            }
            return null;
        },
        drawStatus() {
            const t = this;
            const parts = [];
            if (t._caretLine) parts.push(`Ln ${t._caretLine}, Col ${t._caretColumn}`);
            if (t._sels.length > 1) parts.push(`${t._sels.length} selections`);
            parts.push(t._indent === '\t' ? 'Tabs' : `Spaces: ${t._indent.length}`);
            if (t._syntax) parts.push(t._syntax);
            const errors = (t._diagnostics || []).filter(item => item.severity === 'error').length;
            const warnings = (t._diagnostics || []).filter(item => item.severity === 'warning').length;
            if (errors) parts.push(`${errors} error${errors === 1 ? '' : 's'}`);
            if (warnings) parts.push(`${warnings} warning${warnings === 1 ? '' : 's'}`);
            if (t._lsp?.state === 'running') parts.push(`${t._lsp.language} language server`);
            if (t._message) parts.push(t._message);
            if (t._tooLarge) parts.push('Too large to edit');
            t._status.textContent = parts.join(' · ');
        },

        /* ---- Highlighting ---- */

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
            const text = t.value;
            const syntax = await t.send(() => proxy.open(docId, t._path, text));
            if (docId !== t._docId) return;
            if (syntax === undefined) {
                t.stopHighlight();
                return;
            }
            t._syntax = syntax || '';
            t.drawStatus();
            t.askTokens();
        },
        /** Asks for the tokens of the lines in view, once edits and scrolling have paused. */
        askTokens() {
            const t = this;
            clearTimeout(t._askTimer);
            t._askTimer = setTimeout(async () => {
                if (!t._docId || !webui.proxy?.highlight) return;
                const { first, last } = t.visibleRange();
                const firstLine = t.lineOfRow(first);
                const lastLine = last > first ? t.lineOfRow(last - 1) + 1 : firstLine;
                const version = t._version;
                const docId = t._docId;
                const tokens = await t.send(() => webui.proxy.highlight.lines(docId, firstLine, lastLine));
                if (!Array.isArray(tokens) || version !== t._version || docId !== t._docId) return;
                // A line the reply has no tokens for is drawn plain, rather than asked for again and again.
                for (let line = firstLine; line < lastLine; line++) t._tokens.set(line, tokens[line - firstLine] || []);
                t.draw();
            }, 30);
        },

        /* ---- Find ---- */

        openFind(replace) {
            const t = this;
            t._findBar.hidden = false;
            t._replaceRow.hidden = !replace || t._input.readOnly;
            const primary = t.primarySelection();
            const selected = t.textBetween(from(primary), to(primary));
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
            t.focus();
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
            const value = t.value;
            if (pattern) {
                for (const match of value.matchAll(pattern)) {
                    if (match[0] === '') continue;
                    t._matches.push([match.index, match.index + match[0].length]);
                    if (t._matches.length >= MOST_MATCHES) break;
                }
            }
            const caretAt = keep && t._match >= 0 && t._matchStart !== undefined ? t._matchStart : t.offsetOf(from(t.primarySelection()));
            t._match = t._matches.findIndex(([start]) => start >= caretAt);
            if (t._match === -1 && t._matches.length) t._match = 0;
            t.drawCount(pattern);
            if (t._match >= 0) t.showMatch();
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
        /** Selects the current match and scrolls to it. */
        showMatch() {
            const t = this;
            const [start, end] = t._matches[t._match] || [];
            if (start === undefined) return;
            t._matchStart = start;
            t.setSelections([{ anchor: t.posOf(start), head: t.posOf(end) }]);
        },
        nextMatch(step) {
            const t = this;
            if (!t._matches.length) return;
            t._match = (t._match + step + t._matches.length) % t._matches.length;
            t.drawCount();
            t.showMatch();
        },
        /** Replaces the selected match, then moves on to the next. */
        replaceOne() {
            const t = this;
            if (t._input.readOnly || t._match < 0) return;
            const [start, end] = t._matches[t._match];
            const pattern = t.pattern();
            const regex = t._regexToggle.getAttribute('aria-pressed') === 'true';
            const value = t.value;
            let replacement = t._replaceInput.value;
            if (regex && pattern) {
                // Matched again where it was found, in the whole text, so lookarounds see what is around it and $1
                // fills in what this match captured.
                const here = new RegExp(pattern.source, `${pattern.flags.replace('g', '')}y`);
                here.lastIndex = start;
                const found = here.exec(value);
                if (!found || found.index + found[0].length !== end) {
                    t.find({ keep: true });
                    return;
                }
                here.lastIndex = start;
                const next = value.replace(here, replacement);
                replacement = next.slice(start, next.length - (value.length - end));
            }
            const startPos = t.posOf(start);
            t.applyEdit([{ from: startPos, to: t.posOf(end), text: replacement }], [caret(t.posAfter(startPos, replacement))], { group: '' });
            t._matchStart = start + replacement.length;
            t._match = 0;
            t.find({ keep: true });
            t._replaceInput.focus();
        },
        /** Where `at` ends up after `text` is put there. */
        posAfter(at, text) {
            const lines = text.split('\n');
            return lines.length === 1 ? pos(at.line, at.ch + text.length) : pos(at.line + lines.length - 1, lines[lines.length - 1].length);
        },
        /** Replaces every match in one edit, so one undo puts them all back. */
        replaceAll() {
            const t = this;
            const pattern = t.pattern();
            if (t._input.readOnly || !pattern || !t._matches.length) return;
            const regex = t._regexToggle.getAttribute('aria-pressed') === 'true';
            const replacement = t._replaceInput.value;
            const value = t.value;
            const changes = [];
            for (const found of value.matchAll(pattern)) {
                if (found[0] === '') continue;
                const args = [...found, found.index, value];
                if (found.groups) args.push(found.groups);
                const text = regex ? expandReplacement(replacement, args) : replacement;
                changes.push({ from: t.posOf(found.index), to: t.posOf(found.index + found[0].length), text });
            }
            t.applyEdit(changes, [caret(pos(0, 0))], { group: '' });
            t.find({ keep: false });
            t._count.textContent = `Replaced ${changes.length}`;
        },
        /** Moves the caret to the start of line `number`, counting from 1, and scrolls to it. */
        goToLine(number) {
            const t = this;
            if (!Number.isFinite(number) || number < 1) return;
            const line = Math.min(Math.floor(number), t._lines.length) - 1;
            t.focus();
            t.setSelections([caret(pos(line, 0))]);
        },
        /** Puts the caret at `at`, or selects `at` to `end`, opening folds and scrolling to it. */
        goTo(at, end) {
            const t = this;
            t.focus();
            t.setSelections([{ anchor: t.clip(at), head: t.clip(end ?? at) }]);
        },
        /* ---- Language server ---- */

        /**
         * Runs `work` once everything sent to the language server before it is done, so it gets the edits in the
         * order they were made, and a question after the edits before it.
         */
        lspSend(work) {
            const t = this;
            const next = (t._lspSending || Promise.resolve()).then(work, work);
            t._lspSending = next.catch(() => undefined);
            return next;
        },
        /** Whether the file's language server is running and can answer `feature`. */
        lspHas(feature) {
            const t = this;
            return t._lsp?.state === 'running' && t._lspPath === t._path && (t._lsp.features || []).includes(feature);
        },
        /** Opens the file with its language's server, if a pack covers it, after closing the one shown before. */
        async openLanguage() {
            const t = this;
            const path = t._path;
            t.closeLanguage();
            t.loadDiagnostics();
            if (!path || t._tooLarge || !webui.proxy?.lsp) return;
            const text = t.value;
            const status = await t.lspSend(() => webui.proxy.lsp.open(path, text));
            if (path !== t._path) return;
            t._lsp = status || null;
            if (status?.state === 'running') {
                t._lspPath = path;
                // Edits made while it opened weren't sent, so it is opened again with the text as it is now.
                if (t.value !== text) {
                    const now = t.value;
                    t.lspSend(() => webui.proxy.lsp.open(path, now));
                }
                t.askFolds();
            }
            t.drawStatus();
            t.dispatchEvent(new CustomEvent('language', { detail: status ? { ...status } : null }));
        },
        closeLanguage() {
            const t = this;
            if (t._lspPath) {
                const old = t._lspPath;
                t.lspSend(() => webui.proxy?.lsp?.close(old));
            }
            t._lsp = null;
            t._lspPath = '';
            t.closePopups();
        },
        /** Sends an edit to the language server, as the lines it replaced. */
        lspChange(first, lastOld, lastNew) {
            const t = this;
            if (!t._lspPath || t._lspPath !== t._path) return;
            const path = t._path;
            const lines = t._lines.slice(first, lastNew + 1);
            t.lspSend(() => webui.proxy.lsp.change(path, first, lastOld + 1, lines)).then(taken => {
                // The server lost the file, or lost step with it: it gets the whole text again.
                if (taken === false && path === t._path) {
                    const text = t.value;
                    t.lspSend(() => webui.proxy.lsp.open(path, text));
                }
            });
            clearTimeout(t._foldTimer);
            t._foldTimer = setTimeout(() => t.askFolds(), 800);
        },
        /** Asks a question at the primary caret, after the edits before it. Resolves to undefined when it fails. */
        async ask(kind, extra, at = this.primarySelection().head) {
            const t = this;
            const path = t._path;
            if (!t.lspHas(kind)) return undefined;
            try {
                return await t.lspSend(() => webui.proxy.lsp.request(path, kind, at.line, at.ch, extra));
            } catch (err) {
                t.flash(`${err?.message ?? err}`);
                return undefined;
            }
        },
        /** The server's folding ranges, when it gives them, in place of the editor's own. */
        async askFolds() {
            const t = this;
            if (!t.lspHas('foldingRange')) return;
            const version = t._version;
            const path = t._path;
            const ranges = await t.lspSend(() => webui.proxy.lsp.request(path, 'foldingRange', 0, 0).catch(() => undefined));
            if (version === t._version && path === t._path && Array.isArray(ranges) && ranges.length) t.setFoldRanges(ranges);
        },
        /** A short message in the status bar, for what an action found, gone after a few seconds. */
        flash(text) {
            const t = this;
            t._message = text;
            t.drawStatus();
            clearTimeout(t._messageTimer);
            t._messageTimer = setTimeout(() => {
                t._message = '';
                t.drawStatus();
            }, 5000);
        },

        /* ---- Errors and warnings ---- */

        loadDiagnostics() {
            const t = this;
            t._diagnostics = (t._path && webui.proxy?.lsp?.diagnostics?.(t._path)) || [];
            t.drawDecorations();
            t.drawStatus();
        },
        /** A change replaced `change.from` to `change.to` with `lines`: errors after it move with their text. */
        shiftDiagnostics(change, lines) {
            const t = this;
            if (!t._diagnostics?.length) return;
            const lineDelta = lines.length - 1 - (change.to.line - change.from.line);
            const endCh = (lines.length === 1 ? change.from.ch : 0) + lines[lines.length - 1].length;
            const move = (line, ch) => {
                if (line > change.to.line) return [line + lineDelta, ch];
                if (line === change.to.line && ch >= change.to.ch) return [line + lineDelta, ch - change.to.ch + endCh];
                return [line, ch];
            };
            t._diagnostics = t._diagnostics.map(item => {
                if (cmp(pos(item.line, item.ch), change.to) < 0) return item;
                const [line, ch] = move(item.line, item.ch);
                const [endLine, endCh2] = move(item.endLine ?? item.line, item.endCh ?? item.ch);
                return { ...item, line, ch, endLine, endCh: endCh2 };
            });
        },
        /** Squiggles under the errors and warnings in view, and their marks beside the scrollbar. */
        drawDecorations() {
            const t = this;
            if (!t._decorations) return;
            const metrics = t.metrics();
            const { first, last } = t._drawn || t.visibleRange();
            const marks = [];
            const ruler = [];
            const rows = Math.max(1, t.rowCount());
            for (const item of t._diagnostics || []) {
                const lastLine = Math.min(item.endLine ?? item.line, t._lines.length - 1);
                if (item.line >= t._lines.length) continue;
                const mark = document.createElement('div');
                mark.className = `ruler-mark ${item.severity}`;
                mark.style.top = `${(t.rowOfLine(item.line) / rows) * 100}%`;
                mark.dataset.line = `${item.line}`;
                mark.title = item.message;
                ruler.push(mark);
                for (let line = item.line; line <= lastLine; line++) {
                    if (t.isHidden(line)) continue;
                    const text = t._lines[line];
                    const startCh = line === item.line ? item.ch : indentOf(text).length;
                    const endCh = line === lastLine && line === item.endLine ? item.endCh : text.length;
                    // Each row of a wrapped line the range covers gets its own squiggle.
                    const firstRow = Math.max(first, t.rowOfPos(pos(line, startCh)));
                    const lastRow = Math.min(last - 1, t.rowOfPos(pos(line, Math.max(startCh, Math.min(endCh, text.length) - 1))));
                    for (let row = firstRow; row <= lastRow; row++) {
                        const rowStart = t.rowStartOf(row);
                        const start = columnOf(text, Math.max(startCh, rowStart), rowStart);
                        let end = columnOf(text, Math.min(endCh, t.rowEndOf(row)), rowStart);
                        if (end <= start) end = start + 1;
                        const el = document.createElement('div');
                        el.className = `squiggle ${item.severity}`;
                        el.style.top = `${row * metrics.line + metrics.pad}px`;
                        el.style.left = `${start * metrics.char + metrics.pad}px`;
                        el.style.width = `${(end - start) * metrics.char}px`;
                        el.dataset.line = `${line}`;
                        marks.push(el);
                    }
                }
            }
            t._decorations.replaceChildren(...marks);
            t._ruler.replaceChildren(...ruler);
        },
        diagnosticsAt(at) {
            return (this._diagnostics || []).filter(item => {
                const start = pos(item.line, item.ch);
                const end = pos(item.endLine ?? item.line, item.endCh ?? item.ch);
                return cmp(start, at) <= 0 && (cmp(at, end) <= 0 || same(start, end));
            });
        },

        /* ---- Popups ---- */

        /** Shows `el` at `at`: below the line, or above it with `above`. */
        place(el, at, above = false) {
            const t = this;
            const metrics = t.metrics();
            const { row, column } = t.spot(at);
            el.hidden = false;
            el.classList.toggle('above', above);
            el.style.top = `${(above ? row : row + 1) * metrics.line + metrics.pad}px`;
            el.style.left = `${column * metrics.char + metrics.pad}px`;
        },
        closePopups() {
            const t = this;
            t.closeCompletion();
            t.closeSignature();
            t.hideHover();
            t.closeMenu();
            t.closeRename();
        },

        /* ---- Completion ---- */

        /** Where the word before `at` starts. */
        wordStart(at) {
            const line = this._lines[at.line];
            let ch = at.ch;
            while (ch > 0 && wordChar(line[ch - 1])) ch--;
            return pos(at.line, ch);
        },
        /** Asks for completions at the caret, and shows them filtered by the word typed so far. */
        async askCompletion() {
            const t = this;
            const sel = t.primarySelection();
            if (!t.lspHas('completion') || !isEmpty(sel)) return;
            const asked = sel.head;
            const path = t._path;
            const answer = await t.ask('completion', null, asked);
            const head = t.primarySelection().head;
            if (!answer || path !== t._path || head.line !== asked.line || head.ch < t.wordStart(asked).ch) return;
            t._completion = { items: answer.items || [], start: t.wordStart(asked), line: asked.line, selected: 0 };
            t.filterCompletion();
        },
        /** Shows the completions that match the word before the caret, the ones it starts first. */
        filterCompletion() {
            const t = this;
            const list = t._completion;
            if (!list) return;
            const head = t.primarySelection().head;
            if (head.line !== list.line || head.ch < list.start.ch || t._lines[head.line].slice(list.start.ch, head.ch).split('').some(ch => !wordChar(ch))) {
                t.closeCompletion();
                return;
            }
            const prefix = t._lines[head.line].slice(list.start.ch, head.ch).toLowerCase();
            const key = item => `${item.filterText || item.label}`.toLowerCase();
            const matching = list.items.filter(item => !prefix || key(item).includes(prefix));
            const first = matching.filter(item => key(item).startsWith(prefix));
            list.shown = [...first, ...matching.filter(item => !key(item).startsWith(prefix))].slice(0, 100);
            if (!list.shown.length) {
                t.closeCompletion();
                return;
            }
            list.selected = Math.max(0, Math.min(list.selected, list.shown.length - 1));
            t.drawCompletion();
        },
        drawCompletion() {
            const t = this;
            const list = t._completion;
            const items = list.shown.map((item, index) => {
                const el = document.createElement('div');
                el.className = 'item';
                el.setAttribute('role', 'option');
                el.setAttribute('aria-selected', `${index === list.selected}`);
                el.dataset.index = `${index}`;
                const kind = document.createElement('span');
                kind.className = 'kind';
                kind.textContent = item.kind || '';
                const label = document.createElement('span');
                label.className = 'label';
                label.textContent = item.label;
                const detail = document.createElement('span');
                detail.className = 'detail';
                detail.textContent = item.detail || '';
                el.append(kind, label, detail);
                if (item.documentation) el.title = item.documentation;
                return el;
            });
            t._completionBox.replaceChildren(...items);
            t.place(t._completionBox, list.start);
            items[list.selected]?.scrollIntoView?.({ block: 'nearest' });
        },
        moveCompletion(step) {
            const t = this;
            const list = t._completion;
            list.selected = (list.selected + step + list.shown.length) % list.shown.length;
            t.drawCompletion();
        },
        /** Puts the chosen completion in place of the word typed so far, at every caret. */
        acceptCompletion(index = this._completion?.selected) {
            const t = this;
            const list = t._completion;
            const item = list?.shown?.[index];
            t.closeCompletion();
            if (!item) return;
            const head = t.primarySelection().head;
            let back = head.ch - list.start.ch;
            const range = item.range;
            if (range && range.line === head.line && range.endLine === head.line && range.ch <= head.ch) back = head.ch - range.ch;
            const changes = t._sels.map(sel => ({ from: pos(sel.head.line, Math.max(0, sel.head.ch - back)), to: sel.head, text: item.insertText }));
            const sorted = [...changes].sort((a, b) => cmp(a.from, b.from));
            const overlap = sorted.some((change, at) => at > 0 && cmp(change.from, sorted[at - 1].to) < 0);
            const made = overlap ? [changes[t._primary]] : changes;
            t.applyEdit(made, t.finalRanges(made).map(range => caret(range.to)), { group: '' });
        },
        closeCompletion() {
            const t = this;
            t._completion = null;
            if (t._completionBox) t._completionBox.hidden = true;
        },
        /** After typing: completion and signature help, as the server's trigger characters say. */
        afterTyping(text) {
            const t = this;
            if (!t._lsp) return;
            if (t._completion) t.filterCompletion();
            const one = text.length === 1;
            if (one && (t._lsp.completionTriggers || []).includes(text)) {
                t.askCompletion();
            } else if (one && wordChar(text) && !t._completion) {
                clearTimeout(t._completeTimer);
                t._completeTimer = setTimeout(() => t.askCompletion(), 150);
            }
            if (one && (t._lsp.signatureTriggers || []).includes(text)) t.askSignature();
            else if (text === ')') t.closeSignature();
        },

        /* ---- Signature help and hover ---- */

        async askSignature() {
            const t = this;
            if (!t.lspHas('signatureHelp')) return;
            const at = t.primarySelection().head;
            const help = await t.ask('signatureHelp', null, at);
            if (!help?.label || !same(at, t.primarySelection().head)) {
                if (!help?.label) t.closeSignature();
                return;
            }
            const box = t._signatureBox;
            const label = help.label;
            const [start, end] = Array.isArray(help.parameters?.[help.active]) ? help.parameters[help.active] : [0, 0];
            const active = document.createElement('strong');
            active.textContent = label.slice(start, end);
            const line = document.createElement('div');
            line.className = 'signature-label';
            line.append(label.slice(0, start), active, label.slice(end));
            const parts = [line];
            if (help.documentation) {
                const doc = document.createElement('div');
                doc.className = 'doc';
                doc.textContent = plainMarkdown(help.documentation);
                parts.push(doc);
            }
            box.replaceChildren(...parts);
            t.place(box, at, true);
        },
        closeSignature() {
            if (this._signatureBox) this._signatureBox.hidden = true;
        },
        onHoverMove(ev) {
            const t = this;
            clearTimeout(t._hoverTimer);
            if (ev.buttons || ev.target.closest?.('.popup')) return;
            const x = ev.clientX;
            const y = ev.clientY;
            t._hoverTimer = setTimeout(() => t.hoverAt(x, y), 450);
        },
        /** Shows the errors at a point, and what the server says about it. */
        async hoverAt(x, y) {
            const t = this;
            const at = t.positionAt(x, y);
            const box = t._sizer.getBoundingClientRect();
            const metrics = t.metrics();
            const column = (x - box.left - metrics.pad) / metrics.char;
            const rowStart = t.rowStartOf(t.rowOfPos(at));
            if (column < 0 || column > columnOf(t._lines[at.line], t.rowEndOf(t.rowOfPos(at)), rowStart) + 0.5) {
                t.hideHover();
                return;
            }
            const parts = t.diagnosticsAt(at).map(item => `${item.severity === 'error' ? 'Error' : item.severity === 'warning' ? 'Warning' : 'Note'}: ${item.message}${item.source ? ` (${item.source})` : ''}`);
            t._hoverAt = at;
            const show = () => {
                if (!parts.length) {
                    t.hideHover();
                    return;
                }
                const lines = parts.map(text => {
                    const el = document.createElement('div');
                    el.textContent = text;
                    return el;
                });
                t._hoverBox.replaceChildren(...lines);
                t.place(t._hoverBox, at);
            };
            show();
            if (!t.lspHas('hover')) return;
            const version = t._version;
            const answer = await t.lspSend(() => webui.proxy.lsp.request(t._path, 'hover', at.line, at.ch).catch(() => undefined));
            if (version !== t._version || t._hoverAt !== at) return;
            const text = plainMarkdown(answer?.text || '');
            if (text) parts.push(text);
            show();
        },
        hideHover() {
            const t = this;
            clearTimeout(t._hoverTimer);
            t._hoverAt = null;
            if (t._hoverBox) t._hoverBox.hidden = true;
        },

        /* ---- Going places ---- */

        /**
         * Goes to a place: the page showing the editor hears of it first (`navigate`, cancelable), to open another
         * file or remember where it came from; otherwise a place in this file is shown here.
         */
        navigate(place) {
            const t = this;
            const detail = { ...place, from: { path: t._path, ...t.primarySelection().head } };
            const handled = !t.dispatchEvent(new CustomEvent('navigate', { detail, cancelable: true }));
            if (!handled && place.path === t._path) t.goTo(pos(place.line, place.ch), pos(place.endLine ?? place.line, place.endCh ?? place.ch));
        },
        async goToDefinition(kind = 'definition') {
            const t = this;
            if (!t.lspHas(kind)) {
                t.flash(t._lsp ? 'The language server can\'t find definitions.' : 'Install a language pack for this kind of file to go to definitions.');
                return;
            }
            const answer = await t.ask(kind);
            const list = answer?.locations || [];
            if (!list.length) {
                if (answer) t.flash(answer.outside ? 'The definition is outside this project.' : 'No definition found.');
                return;
            }
            if (list.length === 1) t.navigate(list[0]);
            else t.dispatchEvent(new CustomEvent('references', { detail: { title: 'Definitions', ...answer } }));
        },
        async findReferences() {
            const t = this;
            if (!t.lspHas('references')) {
                t.flash(t._lsp ? 'The language server can\'t find references.' : 'Install a language pack for this kind of file to find references.');
                return;
            }
            const at = t.primarySelection().head;
            const word = t.wordAt(at);
            const answer = await t.ask('references', null, at);
            if (!answer) return;
            if (!answer.locations.length) {
                t.flash('No references found.');
                return;
            }
            t.dispatchEvent(new CustomEvent('references', {
                detail: { title: `References to ${word ? t.textBetween(word.anchor, word.head) : 'this'}`, ...answer },
            }));
        },
        /** Makes text edits ([{line, ch, endLine, endCh, text}]) to this file as one step for undo. */
        applyTextEdits(edits, { keepCarets = false } = {}) {
            const t = this;
            const changes = edits
                .map(edit => ({ from: t.clip(pos(edit.line, edit.ch)), to: t.clip(pos(edit.endLine, edit.endCh)), text: `${edit.text ?? ''}`.replace(/\r\n?/g, '\n') }))
                .sort((a, b) => cmp(a.from, b.from));
            if (!changes.length || changes.some((change, at) => at > 0 && cmp(change.from, changes[at - 1].to) < 0)) return false;
            const after = keepCarets
                ? t._sels.map(sel => ({ ...sel }))
                : t.finalRanges(changes).slice(-1).map(range => caret(range.to));
            t.applyEdit(changes, after, { group: '' });
            return true;
        },
        renameSymbol() {
            const t = this;
            if (!t.lspHas('rename')) {
                t.flash(t._lsp ? 'The language server can\'t rename.' : 'Install a language pack for this kind of file to rename symbols.');
                return;
            }
            const word = t.wordAt(t.primarySelection().head);
            if (!word) {
                t.flash('Put the caret on a name to rename it.');
                return;
            }
            t._renameAt = word.anchor;
            t._renameInput.value = t.textBetween(word.anchor, word.head);
            t.place(t._renameBox, word.anchor);
            t._renameInput.focus();
            t._renameInput.select();
        },
        async finishRename() {
            const t = this;
            const name = t._renameInput.value.trim();
            const at = t._renameAt;
            t.closeRename();
            t.focus();
            if (!name || !at) return;
            const answer = await t.ask('rename', { newName: name }, at);
            if (!answer) return;
            const files = answer.files || {};
            const others = Object.fromEntries(Object.entries(files).filter(([path]) => path !== t._path));
            if (files[t._path]) t.applyTextEdits(files[t._path], { keepCarets: true });
            const count = Object.keys(files).length;
            if (Object.keys(others).length) {
                // Other files are changed by the page showing the editor, as changes to review and save.
                const handled = !t.dispatchEvent(new CustomEvent('rename-edits', { detail: { files: others }, cancelable: true }));
                if (!handled) {
                    t.flash(`Renamed here. ${Object.keys(others).length} other files use it, and weren't changed.`);
                    return;
                }
            }
            t.flash(count ? `Renamed in ${count} file${count === 1 ? '' : 's'}.` : 'Nothing to rename.');
        },
        closeRename() {
            const t = this;
            t._renameAt = null;
            if (t._renameBox) t._renameBox.hidden = true;
        },
        async formatDocument() {
            const t = this;
            if (t._input.readOnly) return;
            if (!t.lspHas('formatting')) {
                t.flash(t._lsp ? 'The language server can\'t format.' : 'Install a language pack for this kind of file to format it.');
                return;
            }
            const version = t._version;
            const edits = await t.ask('formatting', { tabSize: t._indent === '\t' ? TAB : t._indent.length, insertSpaces: t._indent !== '\t' });
            if (!Array.isArray(edits)) return;
            if (version !== t._version) {
                t.flash('The file changed while it was formatted. Format it again.');
                return;
            }
            if (!edits.length) t.flash('Already formatted.');
            else if (t.applyTextEdits(edits, { keepCarets: true })) t.flash('Formatted.');
        },

        /* ---- Go to Symbol ---- */

        async openSymbols() {
            const t = this;
            let list;
            if (t.lspHas('documentSymbol')) list = await t.ask('documentSymbol');
            else if (t._docId) list = await t.send(() => webui.proxy?.highlight?.symbols?.(t._docId));
            t._symbols = Array.isArray(list) ? list : [];
            t._symbolPicker.hidden = false;
            t._symbolFilter.value = '';
            t._symbolSelected = 0;
            t.drawSymbols();
            t._symbolFilter.focus();
        },
        drawSymbols() {
            const t = this;
            const filter = t._symbolFilter.value.trim().toLowerCase();
            t._symbolsShown = t._symbols.filter(item => !filter || `${item.name}`.toLowerCase().includes(filter)).slice(0, 300);
            t._symbolSelected = Math.max(0, Math.min(t._symbolSelected, t._symbolsShown.length - 1));
            const rows = t._symbolsShown.map((item, index) => {
                const el = document.createElement('div');
                el.className = 'item';
                el.setAttribute('role', 'option');
                el.setAttribute('aria-selected', `${index === t._symbolSelected}`);
                el.dataset.index = `${index}`;
                el.style.paddingLeft = `${0.5 + (item.depth || 0)}em`;
                const kind = document.createElement('span');
                kind.className = 'kind';
                kind.textContent = item.kind || '';
                const name = document.createElement('span');
                name.className = 'label';
                name.textContent = item.name;
                const line = document.createElement('span');
                line.className = 'detail';
                line.textContent = `${item.line + 1}`;
                el.append(kind, name, line);
                return el;
            });
            if (!rows.length) {
                const none = document.createElement('div');
                none.className = 'none';
                none.textContent = t._symbols.length ? 'No symbols match.' : 'This file has no symbols.';
                rows.push(none);
            }
            t._symbolList.replaceChildren(...rows);
            t._symbolList.children[t._symbolSelected]?.scrollIntoView?.({ block: 'nearest' });
        },
        chooseSymbol(index = this._symbolSelected) {
            const t = this;
            const item = t._symbolsShown?.[index];
            t.closeSymbols();
            if (item) t.navigate({ path: t._path, line: item.line, ch: item.ch, endLine: item.endLine, endCh: item.endCh });
        },
        closeSymbols() {
            const t = this;
            t._symbolPicker.hidden = true;
            t.focus();
        },

        /* ---- Context menu ---- */

        openMenu(x, y) {
            const t = this;
            const has = feature => t.lspHas(feature);
            const editable = !t._input.readOnly;
            const items = [
                ['Go to Definition', 'F12', () => t.goToDefinition(), has('definition')],
                ['Go to Type Definition', '', () => t.goToDefinition('typeDefinition'), has('typeDefinition')],
                ['Find References', 'Shift+F12', () => t.findReferences(), has('references')],
                ['Rename Symbol', 'F2', () => t.renameSymbol(), has('rename') && editable],
                ['Format Document', 'Shift+Alt+F', () => t.formatDocument(), has('formatting') && editable],
                ['Go to Symbol', 'Ctrl+Shift+O', () => t.openSymbols(), true],
                null,
                ['Cut', 'Ctrl+X', () => t.clipboardAction('cut'), editable],
                ['Copy', 'Ctrl+C', () => t.clipboardAction('copy'), true],
                ['Paste', 'Ctrl+V', () => t.clipboardAction('paste'), editable],
                null,
                ['Fold', 'Ctrl+Shift+[', () => t.foldAtCarets(), true],
                ['Unfold All', 'Ctrl+K Ctrl+J', () => t.unfoldAll(), t._folds.length > 0],
            ];
            const rows = items.map(item => {
                if (!item) {
                    const line = document.createElement('div');
                    line.className = 'separator';
                    line.setAttribute('role', 'separator');
                    return line;
                }
                const [label, keys, action, enabled] = item;
                const button = document.createElement('button');
                button.type = 'button';
                button.setAttribute('role', 'menuitem');
                button.disabled = !enabled;
                const name = document.createElement('span');
                name.textContent = label;
                const shortcut = document.createElement('span');
                shortcut.className = 'keys';
                shortcut.textContent = keys;
                button.append(name, shortcut);
                button.addEventListener('mousedown', ev => ev.preventDefault());
                button.addEventListener('click', () => {
                    t.closeMenu();
                    t.focus();
                    action();
                });
                return button;
            });
            t._menu.replaceChildren(...rows);
            const host = t.getBoundingClientRect();
            t._menu.hidden = false;
            t._menu.style.left = `${Math.max(0, x - host.left)}px`;
            t._menu.style.top = `${Math.max(0, y - host.top)}px`;
            t._menuIndex = -1;
        },
        /** Opens the menu at the caret, for Shift+F10 and the menu key. */
        openMenuAtCaret() {
            const t = this;
            const metrics = t.metrics();
            const head = t.primarySelection().head;
            const box = t._sizer.getBoundingClientRect();
            const spot = t.spot(head);
            t.openMenu(box.left + spot.column * metrics.char + metrics.pad, box.top + (spot.row + 1) * metrics.line + metrics.pad);
            t.moveMenu(1);
        },
        moveMenu(step) {
            const t = this;
            const buttons = [...t._menu.querySelectorAll('button:not([disabled])')];
            if (!buttons.length) return;
            t._menuIndex = (t._menuIndex + step + buttons.length) % buttons.length;
            buttons.forEach((button, index) => button.classList.toggle('active', index === t._menuIndex));
        },
        activateMenu() {
            const t = this;
            const buttons = [...t._menu.querySelectorAll('button:not([disabled])')];
            buttons[t._menuIndex]?.click();
        },
        closeMenu() {
            const t = this;
            if (t._menu) t._menu.hidden = true;
        },
        /** Cut, copy and paste from the menu, as the keys do. */
        async clipboardAction(kind) {
            const t = this;
            t.focus();
            if (kind !== 'paste') {
                if (!document.execCommand?.(kind)) {
                    const { text } = t.copiedText();
                    await navigator.clipboard?.writeText?.(text).catch(() => undefined);
                    if (kind === 'cut' && !t._input.readOnly) t.replaceSelections('', '');
                }
                return;
            }
            const text = await navigator.clipboard?.readText?.().catch(() => undefined);
            if (typeof text === 'string') t.paste(text.replace(/\r\n?/g, '\n'));
            else t.flash('Paste with Ctrl+V.');
        },
        /** The keys of the language features and popups, as a function to run, or null for keys they don't use. */
        keyAction(ev) {
            const t = this;
            const mod = ev.ctrlKey || ev.metaKey;
            const key = ev.key;
            if (!t._menu.hidden) {
                if (key === 'ArrowDown') return () => t.moveMenu(1);
                if (key === 'ArrowUp') return () => t.moveMenu(-1);
                if (key === 'Enter') return () => t.activateMenu();
                if (key === 'Escape' || key === 'Tab') return () => t.closeMenu();
            }
            if (t._completion && !t._completionBox.hidden && !mod && !ev.altKey) {
                if (key === 'ArrowDown') return () => t.moveCompletion(1);
                if (key === 'ArrowUp') return () => t.moveCompletion(-1);
                if (key === 'PageDown') return () => t.moveCompletion(8);
                if (key === 'PageUp') return () => t.moveCompletion(-8);
                if ((key === 'Enter' || key === 'Tab') && !ev.shiftKey) return () => t.acceptCompletion();
                if (key === 'Escape') return () => t.closeCompletion();
            }
            if (key === 'Escape' && (!t._signatureBox.hidden || !t._hoverBox.hidden)) {
                return () => {
                    t.closeSignature();
                    t.hideHover();
                };
            }
            if (mod && !ev.altKey && (key === ' ' || ev.code === 'Space')) return () => (ev.shiftKey ? t.askSignature() : t.askCompletion());
            if (key === 'F12' && !mod && !ev.altKey) return () => (ev.shiftKey ? t.findReferences() : t.goToDefinition());
            if (key === 'F2' && !mod && !ev.altKey && !ev.shiftKey) return () => t.renameSymbol();
            if (ev.shiftKey && ev.altKey && !mod && ev.code === 'KeyF') return () => t.formatDocument();
            if (mod && ev.shiftKey && !ev.altKey && ev.code === 'KeyO') return () => t.openSymbols();
            if ((key === 'F10' && ev.shiftKey && !mod) || key === 'ContextMenu') return () => t.openMenuAtCaret();
            return null;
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
position:relative;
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
min-width:4.5em;
overflow:hidden;
position:relative;
font-family:var(--code-font);
font-size:var(--code-font-size, 0.9rem);
line-height:1.5;
border-right:1px solid color-mix(in srgb, currentColor 15%, transparent);
user-select:none;
}
.gutter-lines {
padding-left:8px;
will-change:transform;
}
.gutter-row {
line-height:var(--code-row, 1.5);
display:flex;
align-items:center;
gap:2px;
height:var(--code-row, 1.5em);
white-space:pre;
}
.gutter-row .number {
flex:1 1 auto;
text-align:right;
opacity:0.6;
}
.fold-toggle {
flex:0 0 auto;
width:1em;
height:1em;
cursor:pointer;
opacity:0.55;
}
.fold-toggle:hover, .fold-toggle.folded {
opacity:1;
}
.gutter-row:not(:has(.fold-toggle))::after {
content:'';
width:1em;
flex:0 0 auto;
}
.scroller {
position:relative;
flex:1 1 auto;
overflow:auto;
min-width:0;
cursor:text;
}
.sizer {
position:relative;
min-width:100%;
min-height:100%;
}
.layer, .probe, .marks, .cursors, textarea.input {
font-family:var(--code-font);
font-size:var(--code-font-size, 0.9rem);
line-height:1.5;
tab-size:4;
-moz-tab-size:4;
letter-spacing:0;
font-variant-ligatures:none;
}
textarea.input {
position:absolute;
width:1em;
height:var(--code-row, 1.5em);
padding:0;
margin:0;
border:0;
outline:none;
resize:none;
overflow:hidden;
opacity:0;
color:transparent;
background:transparent;
caret-color:transparent;
z-index:0;
white-space:pre;
}
.layer {
position:absolute;
left:8px;
right:0;
margin:0;
white-space:pre;
pointer-events:none;
z-index:2;
}
.line {
white-space:pre;
height:var(--code-row, 1.5em);
line-height:var(--code-row, 1.5);
}
.marks, .cursors {
position:absolute;
inset:0;
pointer-events:none;
}
.marks {
z-index:1;
}
.cursors {
z-index:3;
}
.current-line {
position:absolute;
left:0;
right:0;
height:var(--code-row, 1.5em);
background:color-mix(in srgb, currentColor 6%, transparent);
}
.selection {
position:absolute;
height:var(--code-row, 1.5em);
background:color-mix(in srgb, var(--color-info, #3a76f0) 40%, transparent);
}
.caret {
position:absolute;
width:2px !important;
height:var(--code-row, 1.5em);
margin-left:-1px;
background:var(--code-text);
opacity:0.55;
}
:host(.focused) .caret {
opacity:1;
animation:blink 1.1s steps(1) infinite;
}
@media (prefers-reduced-motion: reduce) {
:host(.focused) .caret { animation:none; }
}
@keyframes blink {
50% { opacity:0; }
}
.bracket {
position:absolute;
height:var(--code-row, 1.5em);
box-sizing:border-box;
border:1px solid color-mix(in srgb, currentColor 60%, transparent);
border-radius:2px;
}
.fold-mark {
display:inline-block;
margin-left:0.5ch;
padding:0 0.4ch;
border-radius:3px;
background:color-mix(in srgb, currentColor 18%, transparent);
pointer-events:auto;
cursor:pointer;
}
.probe {
position:absolute;
visibility:hidden;
white-space:pre;
/* A block, so its height is the line height the text is drawn with. An inline box is only the font's own height,
   which put carets, selections and clicks a little higher on each line down the file. */
display:block;
width:max-content;
}
.status-bar {
display:flex;
align-items:center;
gap:8px;
padding:2px 8px;
font-size:0.8rem;
border-top:1px solid color-mix(in srgb, currentColor 15%, transparent);
min-height:1.2em;
}
.status {
flex:1 1 auto;
opacity:0.8;
}
.wrap-toggle {
flex:0 0 auto;
font:inherit;
padding:0 6px;
border:1px solid color-mix(in srgb, currentColor 30%, transparent);
border-radius:4px;
background:transparent;
color:inherit;
cursor:pointer;
opacity:0.6;
}
.wrap-toggle[aria-pressed="true"] {
opacity:1;
background:color-mix(in srgb, currentColor 15%, transparent);
}
.decorations {
position:absolute;
inset:0;
pointer-events:none;
z-index:2;
}
.squiggle {
position:absolute;
height:var(--code-row, 1.5em);
box-sizing:border-box;
border-bottom:2px wavy var(--color-danger, #e5534b);
}
.squiggle.warning { border-bottom-color:var(--color-warning, #d29922); }
.squiggle.info, .squiggle.hint { border-bottom-color:var(--color-info, #3a76f0); border-bottom-style:dotted; }
.ruler {
position:relative;
flex:0 0 8px;
border-left:1px solid color-mix(in srgb, currentColor 10%, transparent);
}
.ruler-mark {
position:absolute;
left:1px;
right:1px;
height:3px;
cursor:pointer;
background:var(--color-danger, #e5534b);
}
.ruler-mark.warning { background:var(--color-warning, #d29922); }
.ruler-mark.info, .ruler-mark.hint { background:var(--color-info, #3a76f0); }
.popup {
position:absolute;
z-index:5;
max-width:min(60ch, 90vw);
max-height:16em;
overflow:auto;
font-size:0.85rem;
background:var(--code-background-color);
color:var(--code-text);
border:1px solid color-mix(in srgb, currentColor 30%, transparent);
border-radius:4px;
box-shadow:0 4px 14px rgba(0,0,0,0.35);
}
.popup[hidden] { display:none; }
.popup.above { transform:translateY(-100%); }
.hover, .signature {
padding:4px 8px;
white-space:pre-wrap;
font-family:var(--code-font);
cursor:auto;
}
.hover > div + div { margin-top:6px; padding-top:6px; border-top:1px solid color-mix(in srgb, currentColor 20%, transparent); }
.signature .doc { margin-top:4px; opacity:0.85; font-family:inherit; }
.completion, .symbol-list {
min-width:20ch;
font-family:var(--code-font);
cursor:default;
}
.completion .item, .symbol-list .item {
display:flex;
gap:1ch;
padding:1px 6px;
white-space:nowrap;
cursor:pointer;
}
.completion .item[aria-selected="true"], .symbol-list .item[aria-selected="true"] {
background:color-mix(in srgb, var(--color-info, #3a76f0) 40%, transparent);
}
.item .kind { flex:0 0 7ch; opacity:0.65; overflow:hidden; text-overflow:ellipsis; }
.item .label { flex:0 1 auto; }
.item .detail { flex:1 1 auto; opacity:0.65; overflow:hidden; text-overflow:ellipsis; text-align:right; }
.symbol-picker {
display:flex;
flex-direction:column;
gap:4px;
padding:6px;
border-bottom:1px solid color-mix(in srgb, currentColor 20%, transparent);
}
.symbol-picker[hidden] { display:none; }
.symbol-list { max-height:14em; overflow:auto; }
.symbol-list .none { padding:2px 6px; opacity:0.75; }
.rename { padding:2px; }
.rename input { min-width:16ch; }
.menu {
display:flex;
flex-direction:column;
padding:4px 0;
min-width:24ch;
max-height:none;
font-family:inherit;
}
.menu button {
display:flex;
justify-content:space-between;
gap:2em;
border:0;
border-radius:0;
background:transparent;
padding:3px 12px;
text-align:left;
}
.menu button:hover:not([disabled]), .menu button.active { background:color-mix(in srgb, var(--color-info, #3a76f0) 35%, transparent); }
.menu button[disabled] { opacity:0.45; cursor:default; }
.menu .keys { opacity:0.7; }
.menu .separator { height:1px; margin:4px 0; background:color-mix(in srgb, currentColor 20%, transparent); }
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
<div class="symbol-picker" hidden>
<div class="row"><input class="symbol-filter" type="text" aria-label="Go to symbol" placeholder="Go to symbol" spellcheck="false"></div>
<div class="symbol-list" role="listbox" aria-label="Symbols"></div>
</div>
</div>
<div class="body">
<div class="gutter"><div class="gutter-lines"></div></div>
<div class="scroller">
<div class="sizer">
<div class="marks"></div>
<div class="decorations" aria-hidden="true"></div>
<div class="layer" aria-hidden="true"></div>
<div class="cursors" aria-hidden="true"></div>
<textarea class="input" spellcheck="false" autocomplete="off" autocapitalize="off" wrap="off" aria-label="File text" aria-multiline="true"></textarea>
<span class="probe" aria-hidden="true">0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789</span>
<div class="popup completion" role="listbox" aria-label="Suggestions" hidden></div>
<div class="popup hover" role="tooltip" hidden></div>
<div class="popup signature" role="tooltip" hidden></div>
<div class="popup rename" hidden><input class="rename-input" type="text" aria-label="New name" spellcheck="false"></div>
</div>
</div>
<div class="ruler" aria-hidden="true"></div>
</div>
<div class="status-bar"><div class="status"></div><button type="button" class="wrap-toggle" aria-pressed="true" title="Wrap long lines to the editor's width (Alt+Z)">Word Wrap</button></div>
<div class="popup menu" role="menu" aria-label="Code" hidden></div>
`
    });
}
