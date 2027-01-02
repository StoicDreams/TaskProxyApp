//! A terminal's screen, read from what a script prints by `alacritty_terminal`, and copied into Fabric UI's
//! `TerminalGrid` to draw. Fabric UI draws and takes keys; this turns keys into the bytes a program reads.

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape as AnsiCursor, NamedColor, Processor, Rgb};
use fabric_ui::widgets::{Cell, CellFlags, CursorShape, TermColor, TerminalCursor, TerminalGrid, TerminalHistory};
use fabric_ui::{Key, Modifiers};
use std::sync::{Arc, Mutex};

/// Lines kept above the screen, to scroll back to.
const SCROLLBACK: usize = 10_000;
/// The most combining marks drawn on one cell (an emoji's joined parts and a letter's accents need a few).
const MOST_MARKS: usize = 16;

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// What the program asked the terminal to answer, such as where the cursor is.
#[derive(Clone, Default)]
struct Replies(Arc<Mutex<Vec<String>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event
            && let Ok(mut replies) = self.0.lock()
        {
            replies.push(text);
        }
    }
}

pub struct Emulator {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
    pub cols: usize,
    pub rows: usize,
}

impl Emulator {
    pub fn new(cols: usize, rows: usize) -> Emulator {
        let (cols, rows) = (cols.max(2), rows.max(1));
        let replies = Replies::default();
        let config = Config {
            scrolling_history: SCROLLBACK,
            ..Config::default()
        };
        Emulator {
            term: Term::new(config, &Size { cols, rows }, replies.clone()),
            parser: Processor::new(),
            replies,
            cols,
            rows,
        }
    }

    /// Reads what the program printed. Returns what the program asked the terminal to answer, which is sent back
    /// only for output arriving live: output replayed, as when a terminal is shown again, was answered when it came.
    pub fn feed(&mut self, text: &str) -> Vec<String> {
        self.parser.advance(&mut self.term, text.as_bytes());
        self.replies
            .0
            .lock()
            .map(|mut replies| std::mem::take(&mut *replies))
            .unwrap_or_default()
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if (cols, rows) != (self.cols, self.rows) {
            self.term.resize(Size { cols: self.cols, rows });
            let narrower = (cols < self.cols).then(|| (self.term.grid().history_size(), self.cursor_row_at(cols)));
            self.term.resize(Size { cols, rows });
            if let Some((scrolled_away, cursor_row)) = narrower {
                self.keep_wrapped_in_sight(cols, rows, scrolled_away, cursor_row);
            }
            (self.cols, self.rows) = (cols, rows);
        }
    }

    /// The screen's row the cursor would be on were the screen `cols` wide, its lines wrapped again from its top.
    fn cursor_row_at(&self, cols: usize) -> usize {
        let grid = self.term.grid();
        let cursor = grid.cursor.point;
        let (mut rows, mut length) = (0, 0);
        for line in 0..cursor.line.0 {
            let row = &grid[Line(line)];
            if row[grid.last_column()].flags.contains(Flags::WRAPLINE) {
                length += grid.columns();
            } else {
                length += (0..grid.columns()).rev().find(|col| row[Column(*col)].c != ' ').map_or(0, |col| col + 1);
                rows += length.div_ceil(cols).max(1);
                length = 0;
            }
        }
        rows + (length + cursor.column.0) / cols
    }

    /// Made narrower, the screen kept its last rows, each row a line wrapped onto sending one up out of sight though
    /// the rows under the cursor were empty: as many come back as there's room for, and none that had scrolled away
    /// before (`scrolled_away` rows had; `cursor_row` is where the cursor would be had none gone up).
    fn keep_wrapped_in_sight(&mut self, cols: usize, rows: usize, scrolled_away: usize, cursor_row: usize) {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = self.term.grid();
        let at = grid.cursor.point.line.0.max(0) as usize;
        let empty = (at + 1..rows).rev().take_while(|line| grid[Line(*line as i32)].is_clear()).count();
        let gone = if scrolled_away == 0 { grid.history_size() } else { cursor_row.saturating_sub(at).min(grid.history_size()) };
        let back = gone.min(empty);
        if back > 0 {
            // (A taller screen takes rows back from above, and a shorter one drops the empty ones at its end)
            self.term.resize(Size { cols, rows: rows + back });
            self.term.resize(Size { cols, rows });
        }
    }

    /// Scrolls the view `lines` back into the scrollback (negative: towards the end). Returns how far it moved.
    pub fn scroll(&mut self, lines: i32) -> i32 {
        let before = self.term.grid().display_offset() as i32;
        self.term.scroll_display(Scroll::Delta(lines));
        self.term.grid().display_offset() as i32 - before
    }

    /// Whether the program asked for the cursor keys' application form (as vim and less do).
    pub fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Everything it holds as text, the lines scrolled back to and the screen, for Select All to copy.
    pub fn all_text(&self) -> String {
        let grid = self.term.grid();
        let start = Point::new(grid.topmost_line(), Column(0));
        let end = Point::new(grid.bottommost_line(), grid.last_column());
        self.term.bounds_to_string(start, end).trim_end().to_string()
    }

    /// The screen as it is shown, scrolled as it is.
    pub fn to_grid(&self, grid: &mut TerminalGrid) {
        if (grid.cols, grid.rows) != (self.cols, self.rows) {
            *grid = TerminalGrid::new(self.cols, self.rows);
        }
        grid.wrapped = vec![false; self.rows];
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + offset;
            let col = indexed.point.column.0;
            if row < 0 || row as usize >= self.rows || col >= self.cols {
                continue;
            }
            let row = row as usize;
            let source = &indexed.cell;
            if source.flags.contains(Flags::WRAPLINE) && col + 1 == self.cols {
                grid.wrapped[row] = true;
            }
            // (At most `MOST_MARKS` of them: a program printing a letter and endless combining marks grew one cell
            // without bound, copied and laid out every frame)
            let extra = source
                .zerowidth()
                .filter(|marks| !marks.is_empty())
                .map(|marks| marks.iter().take(MOST_MARKS).collect::<String>().into_boxed_str());
            if let Some(cell) = grid.cell_mut(col, row) {
                *cell = Cell {
                    ch: source.c,
                    extra,
                    fg: color(source.fg),
                    bg: color(source.bg),
                    flags: cell_flags(source.flags),
                    link: 0,
                };
            }
        }
        let cursor = content.cursor;
        let row = cursor.point.line.0 + offset;
        grid.cursor = TerminalCursor {
            col: cursor.point.column.0,
            row: row.max(0) as usize,
            // (Scrolled out of sight, whatever its shape: a bar or an underline drew on the top row)
            shape: match cursor.shape {
                _ if row < 0 || row as usize >= self.rows => CursorShape::Hidden,
                AnsiCursor::Underline => CursorShape::Underline,
                AnsiCursor::Beam => CursorShape::Bar,
                AnsiCursor::Hidden => CursorShape::Hidden,
                _ => CursorShape::Block,
            },
            blinking: false,
        };
    }
}

/// All the rows it holds, for the terminal's minimap.
impl TerminalHistory for Emulator {
    fn rows_above(&self) -> usize {
        self.term.grid().history_size()
    }

    fn scrolled_back(&self) -> usize {
        self.term.grid().display_offset()
    }

    fn read_row(&self, row: usize, columns: usize, out: &mut Vec<Cell>) {
        let grid = self.term.grid();
        if row >= grid.total_lines() {
            return;
        }
        let line = &grid[Line(row as i32 - grid.history_size() as i32)];
        out.extend((0..columns.min(grid.columns())).map(|col| {
            let source = &line[Column(col)];
            Cell { ch: source.c, fg: color(source.fg), bg: color(source.bg), flags: cell_flags(source.flags), ..Cell::default() }
        }));
    }
}

/// A cell's flags as Fabric UI's.
fn cell_flags(source: Flags) -> CellFlags {
    let mut flags = CellFlags::NONE;
    if source.is_empty() {
        return flags;
    }
    for (from, to) in [
        (Flags::BOLD, CellFlags::BOLD),
        (Flags::ITALIC, CellFlags::ITALIC),
        (Flags::UNDERLINE, CellFlags::UNDERLINE),
        (Flags::DOUBLE_UNDERLINE, CellFlags::DOUBLE_UNDERLINE),
        (Flags::UNDERCURL, CellFlags::CURLY_UNDERLINE),
        (Flags::DOTTED_UNDERLINE, CellFlags::UNDERLINE),
        (Flags::DASHED_UNDERLINE, CellFlags::UNDERLINE),
        (Flags::STRIKEOUT, CellFlags::STRIKETHROUGH),
        (Flags::INVERSE, CellFlags::INVERSE),
        (Flags::DIM, CellFlags::DIM),
        (Flags::HIDDEN, CellFlags::HIDDEN),
        (Flags::WIDE_CHAR, CellFlags::WIDE),
        (Flags::WIDE_CHAR_SPACER, CellFlags::WIDE_SPACER),
        (Flags::LEADING_WIDE_CHAR_SPACER, CellFlags::WIDE_PAD),
    ] {
        if source.contains(from) {
            flags |= to;
        }
    }
    flags
}

/// The 16 ANSI colours, as xterm.js draws them by default, so scripts look as they do in the Tauri app.
const ANSI: [(u8, u8, u8); 16] = [
    (0x00, 0x00, 0x00),
    (0xcd, 0x31, 0x31),
    (0x0d, 0xbc, 0x79),
    (0xe5, 0xe5, 0x10),
    (0x24, 0x72, 0xc8),
    (0xbc, 0x3f, 0xbc),
    (0x11, 0xa8, 0xcd),
    (0xe5, 0xe5, 0xe5),
    (0x66, 0x66, 0x66),
    (0xf1, 0x4c, 0x4c),
    (0x23, 0xd1, 0x8b),
    (0xf5, 0xf5, 0x43),
    (0x3b, 0x8e, 0xea),
    (0xd6, 0x70, 0xd6),
    (0x29, 0xb8, 0xdb),
    (0xe5, 0xe5, 0xe5),
];

/// One of the 256 indexed colours: the 16 ANSI ones, a 6x6x6 cube, then 24 greys.
fn indexed(index: u8) -> (u8, u8, u8) {
    match index {
        0..=15 => ANSI[index as usize],
        16..=231 => {
            let i = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        _ => {
            let grey = 8 + (index - 232) * 10;
            (grey, grey, grey)
        }
    }
}

fn color(color: Color) -> TermColor {
    let rgb = |(r, g, b): (u8, u8, u8)| TermColor::Rgb(r, g, b);
    match color {
        Color::Spec(Rgb { r, g, b }) => TermColor::Rgb(r, g, b),
        Color::Indexed(index) => rgb(indexed(index)),
        Color::Named(named) => match named as usize {
            index @ 0..=15 => rgb(ANSI[index]),
            _ => match named {
                NamedColor::DimBlack => rgb(ANSI[0]),
                NamedColor::DimRed => rgb(ANSI[1]),
                NamedColor::DimGreen => rgb(ANSI[2]),
                NamedColor::DimYellow => rgb(ANSI[3]),
                NamedColor::DimBlue => rgb(ANSI[4]),
                NamedColor::DimMagenta => rgb(ANSI[5]),
                NamedColor::DimCyan => rgb(ANSI[6]),
                NamedColor::DimWhite => rgb(ANSI[7]),
                // The terminal's own foreground and background, from its theme.
                _ => TermColor::Default,
            },
        },
    }
}

/// The bytes a key sends to the program, as xterm sends them, or None for a key that sends nothing.
pub fn key_bytes(key: Key, modifiers: Modifiers, app_cursor: bool) -> Option<String> {
    let arrow = |letter: char| {
        let held = 1 + modifiers.shift as u8 + 2 * modifiers.alt as u8 + 4 * modifiers.ctrl as u8;
        if held > 1 {
            format!("\x1b[1;{held}{letter}")
        } else if app_cursor {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
    };
    let letter = |key: Key| -> Option<char> {
        let name = format!("{key:?}");
        let mut chars = name.chars();
        let first = chars.next()?;
        (chars.next().is_none() && first.is_ascii_uppercase()).then_some(first)
    };
    Some(match key {
        Key::Up => arrow('A'),
        Key::Down => arrow('B'),
        Key::Right => arrow('C'),
        Key::Left => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::PageUp => "\x1b[5~".into(),
        Key::PageDown => "\x1b[6~".into(),
        Key::Insert => "\x1b[2~".into(),
        Key::Delete => "\x1b[3~".into(),
        Key::Backspace => if modifiers.ctrl { "\x08" } else { "\x7f" }.into(),
        Key::Enter => "\r".into(),
        Key::Escape => "\x1b".into(),
        Key::Tab => if modifiers.shift { "\x1b[Z" } else { "\t" }.into(),
        Key::F1 => "\x1bOP".into(),
        Key::F2 => "\x1bOQ".into(),
        Key::F3 => "\x1bOR".into(),
        Key::F4 => "\x1bOS".into(),
        Key::F5 => "\x1b[15~".into(),
        Key::F6 => "\x1b[17~".into(),
        Key::F7 => "\x1b[18~".into(),
        Key::F8 => "\x1b[19~".into(),
        Key::F9 => "\x1b[20~".into(),
        Key::F10 => "\x1b[21~".into(),
        Key::F11 => "\x1b[23~".into(),
        Key::F12 => "\x1b[24~".into(),
        // Ctrl with a letter: its control character, as Ctrl+C is 0x03.
        other if modifiers.ctrl && !modifiers.alt => {
            let letter = letter(other)?;
            char::from(letter as u8 - b'A' + 1).to_string()
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(grid: &TerminalGrid, row: usize) -> String {
        grid.row_text(row, 0, grid.cols).trim_end().to_string()
    }

    #[test]
    fn printed_text_colours_and_new_lines_reach_the_grid() {
        let mut emulator = Emulator::new(20, 4);
        emulator.feed("first\r\n\x1b[31mred\x1b[0m \x1b[1mbold\x1b[0m");
        let mut grid = TerminalGrid::default();
        emulator.to_grid(&mut grid);
        assert_eq!((grid.cols, grid.rows), (20, 4));
        assert_eq!(text(&grid, 0), "first");
        assert_eq!(text(&grid, 1), "red bold");
        assert_eq!(
            grid.cell(0, 1).unwrap().fg,
            TermColor::Rgb(0xcd, 0x31, 0x31)
        );
        assert_eq!(grid.cell(4, 1).unwrap().fg, TermColor::Default);
        assert!(grid.cell(4, 1).unwrap().flags.contains(CellFlags::BOLD));
        assert_eq!((grid.cursor.col, grid.cursor.row), (8, 1));
    }

    /// PowerShell's DarkGray (`Write-Host -ForegroundColor DarkGray`, sent as it sends it: reset, then bright black)
    /// is the palette's bright black, light enough to read on the terminal's dark background (2026-12-07: Publish's
    /// grey lines drew nearly black).
    #[test]
    fn powershells_dark_gray_is_the_palettes_bright_black() {
        let mut emulator = Emulator::new(20, 2);
        emulator.feed("\x1b[39;49m\x1b[90m\x1b[39;49m\x1b[90mx\r\n\x1b[39;49m");
        let mut grid = TerminalGrid::default();
        emulator.to_grid(&mut grid);
        let cell = grid.cell(0, 0).unwrap();
        assert_eq!(cell.fg, TermColor::Rgb(0x66, 0x66, 0x66), "{:?}", cell.flags);
    }

    #[test]
    fn a_line_longer_than_the_screen_wraps_and_is_marked_so() {
        let mut emulator = Emulator::new(5, 3);
        emulator.feed("abcdefgh");
        let mut grid = TerminalGrid::default();
        emulator.to_grid(&mut grid);
        assert_eq!(text(&grid, 0), "abcde");
        assert_eq!(text(&grid, 1), "fgh");
        assert_eq!(grid.wrapped, vec![true, false, false]);
    }

    #[test]
    fn a_redrawn_progress_line_and_a_resize_keep_what_is_shown() {
        let mut emulator = Emulator::new(20, 2);
        emulator.feed("10%\r50%\r100%");
        emulator.resize(30, 4);
        let mut grid = TerminalGrid::default();
        emulator.to_grid(&mut grid);
        assert_eq!((grid.cols, grid.rows), (30, 4));
        assert_eq!(text(&grid, 0), "100%");
    }

    /// A line a narrower screen wraps stays in sight while there's room under it, as does what's after a clear, and
    /// nothing scrolled away comes back (2027-01-02: each row wrapped went up out of sight, a run's first line lost
    /// over an empty screen).
    #[test]
    fn a_line_wrapped_by_a_narrower_screen_stays_in_sight_while_there_is_room() {
        let mut grid = TerminalGrid::new(40, 6);
        let mut emulator = Emulator::new(40, 6);
        emulator.feed("first line is thirty long here\r\nsecond\r\n");
        emulator.resize(20, 6);
        emulator.to_grid(&mut grid);
        assert_eq!((0..4).map(|row| text(&grid, row)).collect::<Vec<_>>(), ["first line is thirty", " long here", "second", ""]);
        assert_eq!((emulator.rows_above(), grid.cursor.row), (0, 3));
        emulator.resize(40, 6);
        emulator.to_grid(&mut grid);
        assert_eq!((text(&grid, 0), text(&grid, 1), grid.cursor.row), ("first line is thirty long here".into(), "second".into(), 2));

        // Full: what has no room scrolls away as ever
        let mut full = Emulator::new(40, 3);
        full.feed("one\r\nfirst line is thirty long here\r\nlast");
        full.resize(20, 3);
        full.to_grid(&mut grid);
        assert_eq!((text(&grid, 0), text(&grid, 2), full.rows_above()), ("first line is thirty".into(), "last".into(), 1));

        // Scrolled away before a clear: it stays away
        let mut cleared = Emulator::new(40, 4);
        cleared.feed("a\r\nb\r\nc\r\nd\r\ne\r\nf\x1b[2J\x1b[Hfirst line is thirty long here\r\n");
        cleared.resize(20, 4);
        cleared.to_grid(&mut grid);
        assert_eq!((text(&grid, 0), text(&grid, 1), grid.cursor.row), ("first line is thirty".into(), " long here".into(), 2));
    }

    #[test]
    fn scrolling_back_shows_earlier_lines_and_stops_at_the_end() {
        let mut emulator = Emulator::new(10, 2);
        emulator.feed("1\r\n2\r\n3\r\n4");
        assert_eq!(emulator.scroll(1), 1);
        let mut grid = TerminalGrid::default();
        emulator.to_grid(&mut grid);
        assert_eq!((text(&grid, 0), text(&grid, 1)), ("2".into(), "3".into()));
        assert_eq!(emulator.scroll(-5), -1);
    }

    /// The minimap reads every row held, the oldest first and the screen's after them, in their colours.
    #[test]
    fn its_history_is_every_row_held_the_oldest_first() {
        let mut emulator = Emulator::new(10, 2);
        emulator.feed("\x1b[31mone\x1b[0m\r\ntwo\r\nthree\r\nfour");
        emulator.scroll(1);
        assert_eq!((emulator.rows_above(), emulator.scrolled_back()), (2, 1));
        let row = |row: usize, columns: usize| {
            let mut cells = Vec::new();
            emulator.read_row(row, columns, &mut cells);
            cells
        };
        let text = |cells: Vec<Cell>| cells.iter().map(|c| c.ch).collect::<String>().trim_end().to_string();
        assert_eq!((0..4).map(|n| text(row(n, 96))).collect::<Vec<_>>(), ["one", "two", "three", "four"]);
        assert_eq!(row(0, 96)[0].fg, TermColor::Rgb(0xcd, 0x31, 0x31));
        assert_eq!(text(row(2, 3)), "thr", "only the columns asked for");
        assert!(row(4, 96).is_empty(), "none past the last");
    }

    /// A cursor scrolled out of sight is hidden whatever its shape (a program's bar or underline cursor drew on the
    /// top row while the lines above were shown).
    #[test]
    fn a_cursor_scrolled_out_of_sight_is_hidden_whatever_its_shape() {
        for (asked, shown) in [("", CursorShape::Block), ("\x1b[6 q", CursorShape::Bar), ("\x1b[4 q", CursorShape::Underline)] {
            let mut emulator = Emulator::new(10, 2);
            emulator.feed(&format!("{asked}1\r\n2\r\n3\r\n4"));
            let mut grid = TerminalGrid::default();
            emulator.to_grid(&mut grid);
            assert_eq!(grid.cursor.shape, shown, "in sight: {asked:?}");
            emulator.scroll(2);
            emulator.to_grid(&mut grid);
            assert_eq!(grid.cursor.shape, CursorShape::Hidden, "scrolled back: {asked:?}");
        }
    }

    #[test]
    fn a_program_asking_where_the_cursor_is_gets_an_answer_to_send() {
        let mut emulator = Emulator::new(10, 3);
        assert_eq!(emulator.feed("ab\x1b[6n"), vec![String::from("\x1b[1;3R")]);
        assert!(emulator.feed("more").is_empty());
    }

    /// A letter followed by endless combining marks draws only a few of them: every one was copied into the cell
    /// drawn, each frame, however many a program printed.
    #[test]
    fn a_cell_draws_only_a_few_of_its_combining_marks() {
        let mut emulator = Emulator::new(10, 2);
        emulator.feed(&format!("a{}", "\u{301}".repeat(5000)));
        let mut grid = TerminalGrid::default();
        emulator.to_grid(&mut grid);
        let marks = grid.cell(0, 0).unwrap().extra.as_deref().unwrap_or_default().chars().count();
        assert_eq!(marks, MOST_MARKS);
        assert_eq!(grid.cell(0, 0).unwrap().ch, 'a');
    }

    #[test]
    fn all_its_text_is_the_lines_scrolled_back_to_and_the_screen() {
        let mut emulator = Emulator::new(20, 3);
        emulator.feed("one\r\ntwo\r\nthree\r\nfour\r\nfive");
        assert_eq!(emulator.all_text(), "one\ntwo\nthree\nfour\nfive");
    }

    #[test]
    fn keys_become_the_bytes_xterm_sends() {
        let none = Modifiers::NONE;
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        assert_eq!(key_bytes(Key::Enter, none, false).as_deref(), Some("\r"));
        assert_eq!(key_bytes(Key::Up, none, false).as_deref(), Some("\x1b[A"));
        assert_eq!(key_bytes(Key::Up, none, true).as_deref(), Some("\x1bOA"));
        assert_eq!(
            key_bytes(Key::Right, ctrl, false).as_deref(),
            Some("\x1b[1;5C")
        );
        assert_eq!(key_bytes(Key::C, ctrl, false).as_deref(), Some("\x03"));
        assert_eq!(
            key_bytes(Key::Backspace, none, false).as_deref(),
            Some("\x7f")
        );
        assert_eq!(key_bytes(Key::C, none, false), None);
        assert_eq!(key_bytes(Key::Num1, ctrl, false), None);
    }

    #[test]
    fn indexed_colours_follow_xterms_palette() {
        assert_eq!(indexed(1), (0xcd, 0x31, 0x31));
        assert_eq!(indexed(16), (0, 0, 0));
        assert_eq!(indexed(231), (255, 255, 255));
        assert_eq!(indexed(232), (8, 8, 8));
        assert_eq!(indexed(255), (238, 238, 238));
    }
}
