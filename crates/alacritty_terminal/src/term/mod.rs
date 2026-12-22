//! Exports the `Term` type which is a high-level API for the Grid.

use std::cmp::{max, min};
use std::ops::{Index, IndexMut, Range};
use std::path::PathBuf;
use std::time::SystemTime;
use std::{env, mem};

use bitflags::bitflags;
use serde::{Deserialize, Serialize};
use tracing::{debug, trace};
use unicode_width::UnicodeWidthChar;

use self::cell::FigFlags;
use crate::ansi::{self, Attr, CharsetIndex, Color, Handler, NamedColor, StandardCharset};
use crate::event::{DelayedEvent, Event, EventListener};
use crate::grid::{Cursor, Dimensions, Grid, Scroll};
use crate::index::{self, Column, Line, Point, Rect};
use crate::term::cell::{Cell, ShellFlags};

pub mod cell;
pub mod color;

/// Minimum number of columns.
///
/// A minimum of 2 is necessary to hold fullwidth unicode characters.
pub const MIN_COLUMNS: usize = 2;

/// Minimum number of visible lines.
pub const MIN_SCREEN_LINES: usize = 1;

/// Default tab interval, corresponding to terminfo `it` value.
const INITIAL_TABSTOPS: usize = 8;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct TermMode: u32 {
        const NONE                = 0;
        const SHOW_CURSOR         = 0b0000_0000_0000_0000_0001;
        const APP_CURSOR          = 0b0000_0000_0000_0000_0010;
        const APP_KEYPAD          = 0b0000_0000_0000_0000_0100;
        const MOUSE_REPORT_CLICK  = 0b0000_0000_0000_0000_1000;
        const BRACKETED_PASTE     = 0b0000_0000_0000_0001_0000;
        const SGR_MOUSE           = 0b0000_0000_0000_0010_0000;
        const MOUSE_MOTION        = 0b0000_0000_0000_0100_0000;
        const LINE_WRAP           = 0b0000_0000_0000_1000_0000;
        const LINE_FEED_NEW_LINE  = 0b0000_0000_0001_0000_0000;
        const ORIGIN              = 0b0000_0000_0010_0000_0000;
        const INSERT              = 0b0000_0000_0100_0000_0000;
        const FOCUS_IN_OUT        = 0b0000_0000_1000_0000_0000;
        const ALT_SCREEN          = 0b0000_0001_0000_0000_0000;
        const MOUSE_DRAG          = 0b0000_0010_0000_0000_0000;
        const MOUSE_MODE          = 0b0000_0010_0000_0100_1000;
        const UTF8_MOUSE          = 0b0000_0100_0000_0000_0000;
        const ALTERNATE_SCROLL    = 0b0000_1000_0000_0000_0000;
        const VI                  = 0b0001_0000_0000_0000_0000;
        const URGENCY_HINTS       = 0b0010_0000_0000_0000_0000;
        const ANY                 = u32::MAX;
    }
}

impl Default for TermMode {
    fn default() -> TermMode {
        TermMode::SHOW_CURSOR | TermMode::LINE_WRAP | TermMode::ALTERNATE_SCROLL | TermMode::URGENCY_HINTS
    }
}

/// Terminal size info.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub struct SizeInfo {
    /// Number of lines in the viewport.
    pub screen_lines: usize,

    /// Number of columns in the viewport.
    pub columns: usize,
}

impl SizeInfo {
    /// A tty can report 0x0 (an unsized pty, a collapsed pane). The grid
    /// indexes `columns - 1` and the last line, so a zero dimension would
    /// panic, and fterm runs in place of the shell, so that takes the tab
    /// down. Clamp the way upstream Alacritty does; the inner pty keeps the
    /// size the outer terminal reported.
    pub fn new(screen_lines: usize, columns: usize) -> SizeInfo {
        SizeInfo {
            screen_lines: max(screen_lines, MIN_SCREEN_LINES),
            columns: max(columns, MIN_COLUMNS),
        }
    }
}

impl Dimensions for SizeInfo {
    #[inline]
    fn columns(&self) -> usize {
        self.columns
    }

    #[inline]
    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    #[inline]
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
}

/// Information about the current command
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct CommandInfo {
    pub command: Option<String>,
    pub shell: Option<String>,
    pub pid: Option<i32>,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub start_time: Option<SystemTime>,
    pub end_time: Option<SystemTime>,
    pub username: Option<String>,
    pub exit_code: Option<i32>,
    /// Typed with a space in front, which asks for it not to be remembered.
    pub leading_space: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ShellContext {
    /// Pid of the shell
    pub pid: Option<i32>,
    /// The current tty
    pub tty: Option<String>,
    /// The name of the current shell
    pub shell: Option<String>,
    /// The full path of the current shell's executable
    pub shell_path: Option<PathBuf>,
    /// Current wsl distro
    pub wsl_distro: Option<String>,
    /// Current working directory
    pub current_working_directory: Option<PathBuf>,
    /// The current session id
    pub session_id: Option<String>,
    /// Username of the user running the shell
    pub username: Option<String>,
}

/// State about the current shell
#[derive(Debug, Clone, Default)]
pub struct ShellState {
    /// Local context for shell
    pub local_context: ShellContext,
    /// If the prompt has been seen
    pub has_seen_prompt: bool,
    /// Preexec is true whenever the user is not interactive with the shell,
    /// i.e. while printing the prompt or running a command
    pub preexec: bool,
    /// Position of start of cmd
    pub cmd_cursor: Option<Point>,
    /// Fish suggestion color
    pub fish_suggestion_color: Option<shell_color::SuggestionColor>,
    /// Zsh autosuggestion color
    pub zsh_autosuggestion_color: Option<shell_color::SuggestionColor>,
    /// Fig autosuggestion color
    pub fig_autosuggestion_color: Option<shell_color::SuggestionColor>,
    /// Nu hint color
    pub nu_hint_color: Option<shell_color::SuggestionColor>,
    /// Color support
    pub color_support: Option<shell_color::ColorSupport>,
    /// Command info
    pub command_info: Option<CommandInfo>,
    /// Fig Log Level
    pub fastab_log_level: Option<String>,
    /// OSC Lock
    pub osc_lock: bool,
}

impl ShellState {
    fn new() -> ShellState {
        ShellState::default()
    }
}

impl ShellState {
    /// Get the current [`ShellContext`]
    pub fn get_context(&self) -> &ShellContext {
        &self.local_context
    }

    /// Get the current [`ShellContext`]
    pub fn get_mut_context(&mut self) -> &mut ShellContext {
        &mut self.local_context
    }
}

#[derive(Debug, Clone)]
pub struct TextBuffer {
    pub buffer: String,
    pub cursor_idx: Option<usize>,
}

pub struct Term<T> {
    /// Currently active grid.
    ///
    /// Tracks the screen buffer currently in use. While the alternate screen buffer is active,
    /// this will be the alternate grid. Otherwise it is the primary screen buffer.
    grid: Grid<Cell>,

    /// Currently inactive grid.
    ///
    /// While the alternate screen buffer is active, this is the primary grid. Outside it there is
    /// none: entering the alternate screen clears every cell anyway, so a full-size second grid
    /// was ~24 bytes a cell of every resident fterm (0.6 MB at 80x300) for a screen most shells
    /// never open. `ALT_SCREEN` is set exactly when this is `Some`.
    inactive_grid: Option<Grid<Cell>>,

    /// The alternate screen's DECSC state, which outlives leaving that screen.
    alt_saved_cursor: Cursor<Cell>,

    /// Index into `charsets`, pointing to what ASCII is currently being mapped to.
    active_charset: CharsetIndex,

    /// Tabstops.
    tabs: TabStops,

    /// Mode flags.
    mode: TermMode,

    /// Scroll region.
    ///
    /// Range going from top to bottom of the terminal, indexed from the top of the viewport.
    scroll_region: Range<Line>,

    /// Proxy for sending events to the event loop.
    event_proxy: T,

    /// Current SGR foreground color (used solely to detect shell autosuggestions).
    pen_fg: Color,

    /// Current SGR background color (used solely to detect shell autosuggestions).
    pen_bg: Color,

    /// State tracked by figterm to determine the current state of the shell
    shell_state: ShellState,

    /// Delay and manually trigger end_prompt/new_cmd on windows.
    windows_delay_end_prompt: bool,

    /// Delayed events that should eventually be manually triggered.
    delayed_events: Vec<DelayedEvent>,
}

impl<T> Term<T> {
    #[inline]
    pub fn scroll_display(&mut self, scroll: Scroll)
    where
        T: EventListener,
    {
        self.grid.scroll_display(scroll);
    }

    pub fn new(size: SizeInfo, event_proxy: T, max_scroll_limit: usize, session_id: String) -> Term<T> {
        let num_cols = size.columns;
        let num_lines = size.screen_lines;

        // TODO: determine max_scroll_limit
        let grid = Grid::new(num_lines, num_cols, max_scroll_limit);

        let tabs = TabStops::new(grid.columns());

        let scroll_region = Line(0)..Line(grid.screen_lines() as i32);

        let mut shell_state = ShellState::new();
        shell_state.get_mut_context().session_id = Some(session_id);
        shell_state.color_support = Some(shell_color::get_color_support());

        Term {
            grid,
            inactive_grid: None,
            alt_saved_cursor: Cursor::default(),
            active_charset: Default::default(),
            tabs,
            mode: Default::default(),
            scroll_region,
            event_proxy,
            pen_fg: Color::Named(NamedColor::Foreground),
            pen_bg: Color::Named(NamedColor::Background),
            shell_state,
            windows_delay_end_prompt: false,
            delayed_events: Vec::new(),
        }
    }

    pub fn new_test(size: SizeInfo, event_proxy: T, max_scroll_limit: usize) -> Term<T> {
        let session_id = "test-session-123".to_string();
        Self::new(size, event_proxy, max_scroll_limit, session_id)
    }

    /// Access to the raw grid data structure.
    pub fn grid(&self) -> &Grid<Cell> {
        &self.grid
    }

    /// Mutable access for swapping out the grid during tests.
    #[cfg(test)]
    pub fn grid_mut(&mut self) -> &mut Grid<Cell> {
        &mut self.grid
    }

    /// Resize terminal to new dimensions.
    pub fn resize(&mut self, size: SizeInfo) {
        let old_cols = self.columns();
        let old_lines = self.screen_lines();

        let num_cols = size.columns;
        let num_lines = size.screen_lines;

        if old_cols == num_cols && old_lines == num_lines {
            debug!("Term::resize dimensions unchanged");
            return;
        }

        debug!("New num_cols is {} and num_lines is {}", num_cols, num_lines);

        // Invalidate selection and tabs only when necessary.
        if old_cols != num_cols {
            // Recreate tabs list.
            self.tabs.resize(num_cols);
        }

        let is_alt = self.mode.contains(TermMode::ALT_SCREEN);
        self.grid.resize(!is_alt, num_lines, num_cols);
        if let Some(inactive_grid) = &mut self.inactive_grid {
            inactive_grid.resize(is_alt, num_lines, num_cols);
        }
        // The alternate grid is dropped while it is not shown, so nothing else
        // brings its saved cursor back inside the window.
        let alt_saved = &mut self.alt_saved_cursor.point;
        alt_saved.line = min(alt_saved.line, Line(num_lines as i32 - 1));
        alt_saved.column = min(alt_saved.column, Column(num_cols - 1));

        // Reset scrolling region.
        self.scroll_region = Line(0)..Line(self.screen_lines() as i32);

        let max_col = self.last_column();
        let bottom_line = self.bottommost_line();
        if let Some(cmd_cursor) = &mut self.shell_state.cmd_cursor {
            cmd_cursor.column = cmd_cursor.column.min(max_col);
            cmd_cursor.line = cmd_cursor.line.min(bottom_line);
        }
    }

    /// Active terminal modes.
    #[inline]
    pub fn mode(&self) -> &TermMode {
        &self.mode
    }

    /// Swap primary and alternate screen buffer.
    pub fn swap_alt(&mut self) {
        if self.mode.contains(TermMode::ALT_SCREEN) {
            // Leaving: restore the primary grid and release the alternate one,
            // keeping only its saved cursor. `ALT_SCREEN` always carries the
            // primary grid; were it missing, only the mode would change.
            let Some(primary) = self.inactive_grid.take() else {
                self.mode.remove(TermMode::ALT_SCREEN);
                return;
            };
            let alt = mem::replace(&mut self.grid, primary);
            self.alt_saved_cursor = alt.saved_cursor;
        } else {
            let mut alt = Grid::new(self.screen_lines(), self.columns(), 0);
            alt.saved_cursor = self.alt_saved_cursor.clone();

            // Set alt screen cursor to the current primary screen cursor.
            alt.cursor = self.grid.cursor.clone();

            // Drop information about the primary screens saved cursor.
            self.grid.saved_cursor = self.grid.cursor.clone();

            // Reset alternate screen contents with the cursor's template, as
            // clearing the kept grid did.
            alt.reset_region(..);

            self.inactive_grid = Some(mem::replace(&mut self.grid, alt));
        }

        self.mode ^= TermMode::ALT_SCREEN;
    }

    /// Scroll screen down.
    ///
    /// Text moves down; clear at bottom
    /// Expects origin to be in scroll range.
    #[inline]
    fn scroll_down_relative(&mut self, origin: Line, mut lines: usize) {
        trace!("Scrolling down relative: origin={}, lines={}", origin, lines);

        if let Some(ref mut cursor) = self.shell_state.cmd_cursor {
            cursor.line += lines as i32;
        }

        lines = min(lines, (self.scroll_region.end - self.scroll_region.start).0 as usize);
        lines = min(lines, (self.scroll_region.end - origin).0 as usize);

        let region = origin..self.scroll_region.end;

        // Scroll between origin and bottom
        self.grid.scroll_down(&region, lines);
    }

    /// Scroll screen up
    ///
    /// Text moves up; clear at top
    /// Expects origin to be in scroll range.
    #[inline]
    fn scroll_up_relative(&mut self, origin: Line, mut lines: usize) {
        trace!("Scrolling up relative: origin={}, lines={}", origin, lines);

        if let Some(ref mut cursor) = self.shell_state.cmd_cursor {
            cursor.line -= lines as i32;
        }

        lines = min(lines, (self.scroll_region.end - self.scroll_region.start).0 as usize);

        let region = origin..self.scroll_region.end;

        self.grid.scroll_up(&region, lines);
    }

    fn deccolm(&mut self)
    where
        T: EventListener,
    {
        // Setting 132 column font makes no sense, but run the other side effects.
        // Clear scrolling region.
        self.set_scrolling_region(1, None);

        // Clear grid.
        self.grid.reset_region(..);
    }

    #[inline]
    pub fn exit(&mut self)
    where
        T: EventListener,
    {
        trace!("Exit");
    }

    /// Insert a linebreak at the current cursor position.
    #[inline]
    fn wrapline(&mut self)
    where
        T: EventListener,
    {
        if !self.mode.contains(TermMode::LINE_WRAP) {
            return;
        }

        trace!("Wrapping input");

        self.grid.cursor_cell().flags.insert(ShellFlags::WRAPLINE);

        if self.grid.cursor.point.line + 1 >= self.scroll_region.end {
            self.linefeed();
        } else {
            self.grid.cursor.point.line += 1;
        }

        self.grid.cursor.point.column = Column(0);
        self.grid.cursor.input_needs_wrap = false;
    }

    /// Write `c` to the cell at the cursor position.
    #[inline(always)]
    fn write_at_cursor(&mut self, c: char) {
        let c = self.grid.cursor.charsets[self.active_charset].map(c);
        let shell_flags = self.grid.cursor.template.flags;
        let fig_flags = self.grid.cursor.template.fig_flags;
        let point = self.grid.cursor.point;

        let existing_flags = self.grid[point.line][point.column].flags;

        // Clear all related cells when overwriting a fullwidth cell.
        if existing_flags.intersects(ShellFlags::WIDE_CHAR | ShellFlags::WIDE_CHAR_SPACER) {
            // Remove wide char and spacer.
            let wide = existing_flags.contains(ShellFlags::WIDE_CHAR);
            if wide && point.column < self.last_column() {
                self.grid[point.line][point.column + 1]
                    .flags
                    .remove(ShellFlags::WIDE_CHAR_SPACER);
            } else if point.column > 0 {
                let row = &mut self.grid[point.line];
                row[point.column - 1].clear_wide();
                row.clear_zerowidth(point.column - 1);
            }

            // Remove leading spacers.
            if point.column <= 1 && point.line != self.topmost_line() {
                let column = self.last_column();
                self.grid[point.line - 1i32][column]
                    .flags
                    .remove(ShellFlags::LEADING_WIDE_CHAR_SPACER);
            }
        }

        let row = &mut self.grid[point.line];
        let cursor_cell = &mut row[point.column];
        cursor_cell.c = c;
        cursor_cell.flags = shell_flags;
        cursor_cell.fig_flags = fig_flags;
        row.clear_zerowidth(point.column);
    }

    /// Get the current [`ShellState`]
    pub fn shell_state(&self) -> &ShellState {
        &self.shell_state
    }

    pub fn get_text_region(&self, rect: &Rect, start_col_offset: Column) -> Option<TextBuffer>
    where
        T: EventListener,
    {
        let (start, end) = {
            let mut start = rect.start;
            start.column += start_col_offset;
            (start, rect.end)
        };

        if start > end {
            return None;
        }

        let mut padding: u32 = 0;
        let cursor = if self.grid().cursor.input_needs_wrap {
            Point::new(self.grid().cursor.point.line + 1, Column(0))
        } else {
            self.grid().cursor.point
        };
        let mut last_char_width: usize = 0;

        let mut buffer = String::with_capacity(rect.size().min(256));
        let mut cursor_idx = match cursor == start {
            true => Some(0),
            false => None,
        };

        let grid = self.grid();
        let last_col = grid.last_column();
        let mut line = start.line;
        let mut col = start.column;
        while line <= end.line {
            let row = &grid[line];
            let row_has_zw = row.has_any_zerowidth();
            let row_end_col = if line == end.line {
                end.column.min(last_col)
            } else {
                last_col
            };
            if col <= row_end_col {
                let slice = &row[col..(row_end_col + 1)];
                for (offset, cell) in slice.iter().enumerate() {
                    let cell_col = Column(col.0 + offset);
                    let next_point = if cell_col == last_col {
                        Point::new(line + 1, Column(0))
                    } else {
                        Point::new(line, cell_col + 1)
                    };

                    if last_char_width > 0 {
                        last_char_width -= 1;
                        if cell_col == rect.end.column {
                            padding = 0;
                        }
                        if next_point == cursor {
                            cursor_idx = Some(buffer.len());
                        }
                        continue;
                    }

                    if cell.c == '\0'
                        || cell.fig_flags.contains(FigFlags::IN_PROMPT)
                        || cell.fig_flags.contains(FigFlags::IN_SUGGESTION)
                    {
                        padding = padding.saturating_add(1);
                    } else {
                        while padding > 0 {
                            buffer.push(' ');
                            padding = padding.saturating_sub(1);
                        }

                        buffer.push(cell.c);
                        if row_has_zw && let Some(zero_width) = row.zerowidth(cell_col) {
                            for &c in zero_width {
                                buffer.push(c);
                            }
                        }

                        last_char_width = if cell.c.is_ascii() {
                            0
                        } else {
                            cell.c.width().unwrap_or(1).saturating_sub(1)
                        };
                    }

                    if cell_col == rect.end.column {
                        padding = 0;
                    }

                    if next_point.line == cursor.line
                        && (next_point.column..=next_point.column + last_char_width).contains(&cursor.column)
                    {
                        cursor_idx = Some(buffer.len());
                        while padding > 0 {
                            buffer.push(' ');
                            padding = padding.saturating_sub(1);
                        }
                    }
                }
            }
            line += 1;
            col = Column(0);
        }

        Some(TextBuffer { buffer, cursor_idx })
    }

    pub fn get_current_buffer(&self) -> Option<TextBuffer>
    where
        T: EventListener,
    {
        match self.shell_state().cmd_cursor {
            Some(cmd_cursor) => {
                if self.topmost_line() > cmd_cursor.line {
                    return None;
                }

                let start = Point::new(cmd_cursor.line, Column(0));
                let min_end_line = self
                    .grid()
                    .cursor
                    .point
                    .line
                    .max(cmd_cursor.line)
                    .min(self.bottommost_line());
                let mut end_line = self.bottommost_line();
                while end_line > min_end_line && self.grid()[end_line].occ == 0 {
                    end_line = Line(end_line.0 - 1);
                }
                let end = Point::new(end_line, self.last_column());

                if start <= end {
                    let rect = Rect { start, end };

                    let mut buffer = self.get_text_region(&rect, Column(*cmd_cursor.column))?;

                    if let Some(cursor_idx) = buffer.cursor_idx {
                        let trimmed_len = buffer.buffer.trim_end().len();
                        buffer.buffer.truncate(trimmed_len);

                        let pad = cursor_idx.saturating_sub(buffer.buffer.len());
                        for _ in 0..pad {
                            buffer.buffer.push(' ');
                        }
                    }

                    Some(buffer)
                } else {
                    None
                }
            },
            None => None,
        }
    }

    pub fn set_windows_delay_end_prompt(&mut self, delay_end_prompt: bool) {
        self.windows_delay_end_prompt = delay_end_prompt;
    }

    fn end_prompt_internal(&mut self, force: bool) {
        if self.windows_delay_end_prompt && !force {
            self.delayed_events.push(DelayedEvent::EndPrompt);
            return;
        }

        trace!("Fig end prompt");
        self.grid.cursor.template.fig_flags.remove(FigFlags::IN_PROMPT);
    }

    fn new_cmd_internal(&mut self, force: bool, session_id: Option<&str>)
    where
        T: EventListener,
    {
        if let Some(remote_session_id) = session_id {
            if remote_session_id.is_empty() {
                // fallback for old shell integrations
                trace!("NewCmd check remote_session_id == \"\"");
            } else if let Some(local_session_id) = &self.shell_state.local_context.session_id {
                trace!(
                    "NewCmd check {remote_session_id} != {local_session_id}: {:?}",
                    remote_session_id != local_session_id
                );
                if remote_session_id != local_session_id {
                    return;
                }
            }
        }

        if self.windows_delay_end_prompt && !force {
            self.delayed_events.push(DelayedEvent::NewCmd);
            return;
        }

        trace!("Fig new command");

        self.shell_state.cmd_cursor = Some(self.grid().cursor.point);
        trace!("New command cursor: {:?}", self.shell_state.cmd_cursor);

        // Add work around for emojis
        if let Ok(cursor_offset) = fastab_os_shim::Env::new().q_prompt_offset_workaround() {
            if let Ok(offset) = cursor_offset.parse::<i32>() {
                self.shell_state.cmd_cursor = self.shell_state.cmd_cursor.map(|cursor| Point {
                    column: Column((cursor.column.0 as i32 - offset).max(0) as usize),
                    line: cursor.line,
                });

                trace!(
                    "Command cursor offset by '{}' to {:?}",
                    offset, self.shell_state.cmd_cursor
                );
            }
        }

        self.shell_state.preexec = false;

        self.event_proxy.send_event(Event::Prompt, &self.shell_state);
        trace!("Prompt event sent");

        if let Some(command) = self.shell_state.command_info.take() {
            self.event_proxy
                .send_event(Event::CommandInfo(&command), &self.shell_state);
            trace!("Command info event sent");
        }
    }

    pub fn get_delayed_events_count(&self) -> usize {
        self.delayed_events.len()
    }

    pub fn flush_delayed_events(&mut self) -> Vec<DelayedEvent>
    where
        T: EventListener,
    {
        while let Some(event) = self.delayed_events.pop() {
            match event {
                DelayedEvent::EndPrompt => {
                    self.end_prompt_internal(true);
                },
                DelayedEvent::NewCmd => {
                    self.new_cmd_internal(true, None);
                },
            }
        }
        self.delayed_events.clone()
    }
}

impl<T> Dimensions for Term<T> {
    #[inline]
    fn columns(&self) -> usize {
        self.grid.columns()
    }

    #[inline]
    fn screen_lines(&self) -> usize {
        self.grid.screen_lines()
    }

    #[inline]
    fn total_lines(&self) -> usize {
        self.grid.total_lines()
    }
}

impl<T: EventListener> Handler for Term<T> {
    /// A character to be displayed.
    #[inline(never)]
    fn input(&mut self, c: char) {
        trace!("Input: {}", c);

        // Number of cells the char will occupy.
        let width = if c.is_ascii() {
            if c.is_ascii_control() {
                return;
            }
            1
        } else {
            match c.width() {
                Some(width) => width,
                None => return,
            }
        };

        // Handle zero-width characters.
        if width == 0 {
            // Get previous column.
            let mut column = self.grid.cursor.point.column;
            if !self.grid.cursor.input_needs_wrap {
                column.0 = column.saturating_sub(1);
            }

            // Put zerowidth characters over first fullwidth character cell.
            let line = self.grid.cursor.point.line;
            if self.grid[line][column].flags.contains(ShellFlags::WIDE_CHAR_SPACER) {
                column.0 = column.saturating_sub(1);
            }

            self.grid[line].push_zerowidth(column, c);
            return;
        }

        // Move cursor to next line.
        if self.grid.cursor.input_needs_wrap {
            self.wrapline();
        }

        // If in insert mode, first shift cells to the right.
        let columns = self.columns();
        if self.mode.contains(TermMode::INSERT) && self.grid.cursor.point.column + width < columns {
            let line = self.grid.cursor.point.line;
            let col = self.grid.cursor.point.column.0;
            let row = &mut self.grid[line];
            row.shift_zerowidth_right(col, width);
            row[..].copy_within(col..(columns - width), col + width);
        }

        if width == 1 {
            self.write_at_cursor(c);
        } else {
            if self.grid.cursor.point.column + 1 >= columns {
                if self.mode.contains(TermMode::LINE_WRAP) {
                    // Insert placeholder before wide char if glyph does not fit in this row.
                    self.grid
                        .cursor
                        .template
                        .flags
                        .insert(ShellFlags::LEADING_WIDE_CHAR_SPACER);
                    self.write_at_cursor(' ');
                    self.grid
                        .cursor
                        .template
                        .flags
                        .remove(ShellFlags::LEADING_WIDE_CHAR_SPACER);
                    self.wrapline();
                } else {
                    // Prevent out of bounds crash when linewrapping is disabled.
                    self.grid.cursor.input_needs_wrap = true;
                    return;
                }
            }

            // Write full width glyph to current cursor cell.
            self.grid.cursor.template.flags.insert(ShellFlags::WIDE_CHAR);
            self.write_at_cursor(c);
            self.grid.cursor.template.flags.remove(ShellFlags::WIDE_CHAR);

            // Write spacer to cell following the wide glyph.
            self.grid.cursor.point.column += 1;
            self.grid.cursor.template.flags.insert(ShellFlags::WIDE_CHAR_SPACER);
            self.write_at_cursor(' ');
            self.grid.cursor.template.flags.remove(ShellFlags::WIDE_CHAR_SPACER);
        }

        if self.grid.cursor.point.column + 1 < columns {
            self.grid.cursor.point.column += 1;
        } else {
            self.grid.cursor.input_needs_wrap = true;
        }

        trace!("Current cursor position: {:?}", self.grid.cursor.point);
    }

    #[inline]
    fn goto(&mut self, line: Line, col: Column) {
        trace!("Going to: line={}, col={}", line, col);
        let (y_offset, max_y) = if self.mode.contains(TermMode::ORIGIN) {
            (self.scroll_region.start, self.scroll_region.end - 1)
        } else {
            (Line(0), self.bottommost_line())
        };

        self.grid.cursor.point.line = max(min(line + y_offset, max_y), Line(0));
        self.grid.cursor.point.column = min(col, self.last_column());
        self.grid.cursor.input_needs_wrap = false;
    }

    #[inline]
    fn goto_line(&mut self, line: Line) {
        trace!("Going to line: {}", line);
        self.goto(line, self.grid.cursor.point.column);
    }

    #[inline]
    fn goto_col(&mut self, col: Column) {
        trace!("Going to column: {}", col);
        self.goto(self.grid.cursor.point.line, col);
    }

    #[inline]
    fn insert_blank(&mut self, count: usize) {
        let columns = self.columns();
        let start = self.grid.cursor.point.column.0;
        let count = min(count, columns.saturating_sub(start));
        if count == 0 {
            return;
        }

        let destination = start + count;
        let line = self.grid.cursor.point.line;
        let row = &mut self.grid[line];
        row.shift_zerowidth_right(start, count);

        let slice = &mut row[..];
        slice.copy_within(start..(columns - count), destination);
        slice[start..destination].fill(Cell::default());
    }

    #[inline]
    fn move_up(&mut self, lines: usize) {
        trace!("Moving up: {}", lines);
        self.goto(self.grid.cursor.point.line - lines, self.grid.cursor.point.column);
    }

    #[inline]
    fn move_down(&mut self, lines: usize) {
        trace!("Moving down: {}", lines);
        self.goto(self.grid.cursor.point.line + lines, self.grid.cursor.point.column);
    }

    #[inline]
    fn move_forward(&mut self, cols: Column) {
        trace!("Moving forward: {}", cols);
        let last_column = self.last_column();
        self.grid.cursor.point.column = min(self.grid.cursor.point.column + cols, last_column);
        self.grid.cursor.input_needs_wrap = false;
    }

    #[inline]
    fn move_backward(&mut self, cols: Column) {
        trace!("Moving backward: {}", cols);
        self.grid.cursor.point.column = Column(self.grid.cursor.point.column.saturating_sub(cols.0));
        self.grid.cursor.input_needs_wrap = false;
    }

    #[inline]
    fn move_down_and_cr(&mut self, lines: usize) {
        trace!("Moving down and cr: {}", lines);
        self.goto(self.grid.cursor.point.line + lines, Column(0));
    }

    #[inline]
    fn move_up_and_cr(&mut self, lines: usize) {
        trace!("Moving up and cr: {}", lines);
        self.goto(self.grid.cursor.point.line - lines, Column(0));
    }

    /// Insert tab at cursor position.
    #[inline]
    fn put_tab(&mut self, mut count: u16) {
        // A tab after the last column is the same as a linebreak.
        if self.grid.cursor.input_needs_wrap {
            self.wrapline();
            return;
        }

        while self.grid.cursor.point.column < self.columns() && count != 0 {
            count -= 1;

            let c = self.grid.cursor.charsets[self.active_charset].map('\t');
            let cell = self.grid.cursor_cell();
            if cell.c == ' ' {
                cell.c = c;
            }

            loop {
                if (self.grid.cursor.point.column + 1) == self.columns() {
                    break;
                }

                self.grid.cursor.point.column += 1;

                if self.tabs[self.grid.cursor.point.column] {
                    break;
                }
            }
        }
    }

    /// Backspace.
    #[inline]
    fn backspace(&mut self) {
        trace!("Backspace");

        if self.grid.cursor.point.column > Column(0) {
            self.grid.cursor.point.column -= 1;
            self.grid.cursor.input_needs_wrap = false;
        }
    }

    /// Carriage return.
    #[inline]
    fn carriage_return(&mut self) {
        trace!("Carriage return");
        self.grid.cursor.point.column = Column(0);
        self.grid.cursor.input_needs_wrap = false;
    }

    /// Linefeed.
    #[inline]
    fn linefeed(&mut self) {
        trace!("Linefeed");
        let next = self.grid.cursor.point.line + 1;
        if next == self.scroll_region.end {
            self.scroll_up(1);
        } else if next < self.screen_lines() {
            self.grid.cursor.point.line += 1;
        }
    }

    /// Set current position as a tabstop.
    #[inline]
    fn bell(&mut self) {
        trace!("Bell");
    }

    #[inline]
    fn substitute(&mut self) {
        trace!("[unimplemented] Substitute");
    }

    /// Run LF/NL.
    ///
    /// LF/NL mode has some interesting history. According to ECMA-48 4th
    /// edition, in LINE FEED mode,
    ///
    /// > The execution of the formatter functions LINE FEED (LF), FORM FEED
    /// > (FF), LINE TABULATION (VT) cause only movement of the active position in
    /// > the direction of the line progression.
    ///
    /// In NEW LINE mode,
    ///
    /// > The execution of the formatter functions LINE FEED (LF), FORM FEED
    /// > (FF), LINE TABULATION (VT) cause movement to the line home position on
    /// > the following line, the following form, etc. In the case of LF this is
    /// > referred to as the New Line (NL) option.
    ///
    /// Additionally, ECMA-48 4th edition says that this option is deprecated.
    /// ECMA-48 5th edition only mentions this option (without explanation)
    /// saying that it's been removed.
    ///
    /// As an emulator, we need to support it since applications may still rely
    /// on it.
    #[inline]
    fn newline(&mut self) {
        self.linefeed();

        if self.mode.contains(TermMode::LINE_FEED_NEW_LINE) {
            self.carriage_return();
        }
    }

    #[inline]
    fn set_horizontal_tabstop(&mut self) {
        trace!("Setting horizontal tabstop");
        self.tabs[self.grid.cursor.point.column] = true;
    }

    #[inline]
    fn scroll_up(&mut self, lines: usize) {
        let origin = self.scroll_region.start;
        self.scroll_up_relative(origin, lines);
    }

    #[inline]
    fn scroll_down(&mut self, lines: usize) {
        let origin = self.scroll_region.start;

        self.scroll_down_relative(origin, lines);
    }

    #[inline]
    fn insert_blank_lines(&mut self, lines: usize) {
        trace!("Inserting blank {} lines", lines);

        let origin = self.grid.cursor.point.line;
        if self.scroll_region.contains(&origin) {
            self.scroll_down_relative(origin, lines);
        }
    }

    #[inline]
    fn delete_lines(&mut self, lines: usize) {
        let origin = self.grid.cursor.point.line;
        let lines = min(self.screen_lines() - origin.0 as usize, lines);

        trace!("Deleting {} lines", lines);

        if lines > 0 && self.scroll_region.contains(&origin) {
            self.scroll_up_relative(origin, lines);
        }
    }

    #[inline]
    fn erase_chars(&mut self, count: Column) {
        let cursor = &self.grid.cursor;

        trace!("Erasing chars: count={}, col={}", count, cursor.point.column);

        let start = cursor.point.column;
        let end = min(start + count, Column(self.columns()));

        let line = cursor.point.line;
        let row = &mut self.grid[line];
        row.clear_zerowidth_range(start.0..end.0);
        row[start..end].fill(Cell::default());
    }

    #[inline]
    fn delete_chars(&mut self, count: usize) {
        let columns = self.columns();
        let start = self.grid.cursor.point.column.0;
        let count = min(count, columns.saturating_sub(start));
        if count == 0 {
            return;
        }

        let end = start + count;
        let line = self.grid.cursor.point.line;
        let row = &mut self.grid[line];
        row.shift_zerowidth_left(start, count);

        let slice = &mut row[..];
        slice.copy_within(end..columns, start);
        slice[(columns - count)..].fill(Cell::default());
    }

    #[inline]
    fn move_backward_tabs(&mut self, count: u16) {
        trace!("Moving backward {} tabs", count);

        for _ in 0..count {
            let mut col = self.grid.cursor.point.column;
            for i in (0..(col.0)).rev() {
                if self.tabs[index::Column(i)] {
                    col = index::Column(i);
                    break;
                }
            }
            self.grid.cursor.point.column = col;
        }
    }

    #[inline]
    fn move_forward_tabs(&mut self, count: u16) {
        trace!("[unimplemented] Moving forward {} tabs", count);
    }

    #[inline]
    fn save_cursor_position(&mut self) {
        trace!("Saving cursor position");

        self.grid.saved_cursor = self.grid.cursor.clone();
    }

    #[inline]
    fn restore_cursor_position(&mut self) {
        trace!("Restoring cursor position");

        self.grid.cursor = self.grid.saved_cursor.clone();
    }

    #[inline]
    fn clear_line(&mut self, mode: ansi::LineClearMode) {
        trace!("Clearing line: {:?}", mode);

        let point = self.grid.cursor.point;
        let row = &mut self.grid[point.line];

        match mode {
            ansi::LineClearMode::Right => {
                row.clear_zerowidth_range(point.column.0..);
                row[point.column..].fill(Cell::default());
            },
            ansi::LineClearMode::Left => {
                row.clear_zerowidth_range(..=point.column.0);
                row[..=point.column].fill(Cell::default());
            },
            ansi::LineClearMode::All => {
                row.clear_all_zerowidth();
                row[..].fill(Cell::default());
            },
        }
    }

    #[inline]
    fn clear_screen(&mut self, mode: ansi::ClearMode) {
        trace!("Clearing screen: {:?}", mode);

        let screen_lines = self.screen_lines();

        match mode {
            ansi::ClearMode::Above => {
                let cursor = self.grid.cursor.point;

                // Fully clear all lines before the current line.
                if cursor.line > Line(0) {
                    self.grid.reset_region(..cursor.line);
                }

                // Clear up to the current column in the current line.
                let end = min(cursor.column + 1, Column(self.columns()));
                let row = &mut self.grid[cursor.line];
                row.clear_zerowidth_range(..end.0);
                row[..end].fill(Cell::default());
            },
            ansi::ClearMode::Below => {
                let cursor = self.grid.cursor.point;
                let row = &mut self.grid[cursor.line];
                row.clear_zerowidth_range(cursor.column.0..);
                row[cursor.column..].fill(Cell::default());

                if (cursor.line.0 as usize) < screen_lines - 1 {
                    self.grid.reset_region((cursor.line + 1)..);
                }
            },
            ansi::ClearMode::All => {
                if self.mode.contains(TermMode::ALT_SCREEN) {
                    self.grid.reset_region(..);
                } else {
                    self.grid.clear_viewport();
                }
            },
            ansi::ClearMode::Saved if self.history_size() > 0 => {
                self.grid.clear_history();
            },
            // We have no history to clear.
            ansi::ClearMode::Saved => (),
        }
    }

    #[inline]
    fn clear_tabs(&mut self, mode: ansi::TabulationClearMode) {
        trace!("Clearing tabs: {:?}", mode);
        match mode {
            ansi::TabulationClearMode::Current => {
                self.tabs[self.grid.cursor.point.column] = false;
            },
            ansi::TabulationClearMode::All => {
                self.tabs.clear_all();
            },
        }
    }

    /// Reset all important fields in the term struct.
    #[inline]
    fn reset_state(&mut self) {
        if let Some(primary) = self.inactive_grid.take() {
            self.grid = primary;
        }
        self.alt_saved_cursor = Cursor::default();
        self.active_charset = Default::default();
        self.pen_fg = Color::Named(NamedColor::Foreground);
        self.pen_bg = Color::Named(NamedColor::Background);
        self.grid.reset();
        self.scroll_region = Line(0)..Line(self.screen_lines() as i32);
        self.tabs = TabStops::new(self.columns());

        // Preserve vi mode across resets.
        self.mode &= TermMode::VI;
        self.mode.insert(TermMode::default());
    }

    #[inline]
    fn reverse_index(&mut self) {
        trace!("Reversing index");
        // If cursor is at the top.
        if self.grid.cursor.point.line == self.scroll_region.start {
            self.scroll_down(1);
        } else {
            self.grid.cursor.point.line = max(self.grid.cursor.point.line - 1, Line(0));
        }
    }

    /// Set a terminal attribute.
    #[inline]
    fn terminal_attribute(&mut self, attr: Attr) {
        trace!("Setting attribute: {:?}", attr);

        let color_match = |color: Color, vtermcolor: shell_color::VTermColor| match (color, vtermcolor) {
            (Color::Named(name), shell_color::VTermColor::Indexed { idx }) => (name as usize % 256) == idx as usize,
            (Color::Indexed(i), shell_color::VTermColor::Indexed { idx }) => i == idx,
            (Color::Spec(rgb), shell_color::VTermColor::Rgb { red, green, blue }) => {
                rgb.r == red && rgb.g == green && rgb.b == blue
            },
            _ => false,
        };

        macro_rules! set_in_suggestion {
            () => {
                let fg = self.pen_fg;
                let bg = self.pen_bg;

                let mut in_suggestion = false;

                if let Some(suggestion_color) = match self.shell_state.get_context().shell.as_deref() {
                    Some("fish") => Some(self.shell_state().fish_suggestion_color.as_ref()),
                    Some("zsh") => Some(match self.shell_state().fig_autosuggestion_color {
                        Some(ref color) => Some(color),
                        None => self.shell_state().zsh_autosuggestion_color.as_ref(),
                    }),
                    Some("nu") => Some(self.shell_state().nu_hint_color.as_ref()),
                    _ => None,
                }
                .flatten()
                {
                    let fg_matches = match suggestion_color.fg() {
                        Some(suggestion_fg) => color_match(fg, suggestion_fg),
                        None => true,
                    };

                    let bg_matches = match suggestion_color.bg() {
                        Some(suggestion_bg) => color_match(bg, suggestion_bg),
                        None => true,
                    };

                    if fg_matches && bg_matches {
                        in_suggestion = true;
                    }
                };

                self.grid
                    .cursor
                    .template
                    .fig_flags
                    .set(FigFlags::IN_SUGGESTION, in_suggestion);
            };
        }

        match attr {
            Attr::Foreground(color) => {
                self.pen_fg = color;
                set_in_suggestion!();
            },
            Attr::Background(color) => {
                self.pen_bg = color;
                set_in_suggestion!();
            },
            Attr::Reset => {
                self.pen_fg = Color::Named(NamedColor::Foreground);
                self.pen_bg = Color::Named(NamedColor::Background);
                self.grid.cursor.template.flags = ShellFlags::empty();
                set_in_suggestion!();
            },
            _ => {
                trace!("Term got unhandled attr: {:?}", attr);
            },
        }
    }

    #[inline]
    fn set_mode(&mut self, mode: ansi::Mode) {
        trace!("Setting mode: {:?}", mode);
        match mode {
            ansi::Mode::UrgencyHints => self.mode.insert(TermMode::URGENCY_HINTS),
            ansi::Mode::SwapScreenAndSetRestoreCursor => {
                if !self.mode.contains(TermMode::ALT_SCREEN) {
                    self.swap_alt();
                }
            },
            ansi::Mode::ShowCursor => self.mode.insert(TermMode::SHOW_CURSOR),
            ansi::Mode::CursorKeys => self.mode.insert(TermMode::APP_CURSOR),
            // Mouse protocols are mutually exclusive.
            ansi::Mode::ReportMouseClicks => {
                self.mode.remove(TermMode::MOUSE_MODE);
                self.mode.insert(TermMode::MOUSE_REPORT_CLICK);
            },
            ansi::Mode::ReportCellMouseMotion => {
                self.mode.remove(TermMode::MOUSE_MODE);
                self.mode.insert(TermMode::MOUSE_DRAG);
            },
            ansi::Mode::ReportAllMouseMotion => {
                self.mode.remove(TermMode::MOUSE_MODE);
                self.mode.insert(TermMode::MOUSE_MOTION);
            },
            ansi::Mode::ReportFocusInOut => self.mode.insert(TermMode::FOCUS_IN_OUT),
            ansi::Mode::BracketedPaste => self.mode.insert(TermMode::BRACKETED_PASTE),
            // Mouse encodings are mutually exclusive.
            ansi::Mode::SgrMouse => {
                self.mode.remove(TermMode::UTF8_MOUSE);
                self.mode.insert(TermMode::SGR_MOUSE);
            },
            ansi::Mode::Utf8Mouse => {
                self.mode.remove(TermMode::SGR_MOUSE);
                self.mode.insert(TermMode::UTF8_MOUSE);
            },
            ansi::Mode::AlternateScroll => self.mode.insert(TermMode::ALTERNATE_SCROLL),
            ansi::Mode::LineWrap => self.mode.insert(TermMode::LINE_WRAP),
            ansi::Mode::LineFeedNewLine => self.mode.insert(TermMode::LINE_FEED_NEW_LINE),
            ansi::Mode::Origin => self.mode.insert(TermMode::ORIGIN),
            ansi::Mode::ColumnMode => self.deccolm(),
            ansi::Mode::Insert => self.mode.insert(TermMode::INSERT),
            ansi::Mode::BlinkingCursor => {},
        }
    }

    #[inline]
    fn unset_mode(&mut self, mode: ansi::Mode) {
        trace!("Unsetting mode: {:?}", mode);
        match mode {
            ansi::Mode::UrgencyHints => self.mode.remove(TermMode::URGENCY_HINTS),
            ansi::Mode::SwapScreenAndSetRestoreCursor => {
                if self.mode.contains(TermMode::ALT_SCREEN) {
                    self.swap_alt();
                }
            },
            ansi::Mode::ShowCursor => self.mode.remove(TermMode::SHOW_CURSOR),
            ansi::Mode::CursorKeys => self.mode.remove(TermMode::APP_CURSOR),
            ansi::Mode::ReportMouseClicks => {
                self.mode.remove(TermMode::MOUSE_REPORT_CLICK);
            },
            ansi::Mode::ReportCellMouseMotion => {
                self.mode.remove(TermMode::MOUSE_DRAG);
            },
            ansi::Mode::ReportAllMouseMotion => {
                self.mode.remove(TermMode::MOUSE_MOTION);
            },
            ansi::Mode::ReportFocusInOut => self.mode.remove(TermMode::FOCUS_IN_OUT),
            ansi::Mode::BracketedPaste => self.mode.remove(TermMode::BRACKETED_PASTE),
            ansi::Mode::SgrMouse => self.mode.remove(TermMode::SGR_MOUSE),
            ansi::Mode::Utf8Mouse => self.mode.remove(TermMode::UTF8_MOUSE),
            ansi::Mode::AlternateScroll => self.mode.remove(TermMode::ALTERNATE_SCROLL),
            ansi::Mode::LineWrap => self.mode.remove(TermMode::LINE_WRAP),
            ansi::Mode::LineFeedNewLine => self.mode.remove(TermMode::LINE_FEED_NEW_LINE),
            ansi::Mode::Origin => self.mode.remove(TermMode::ORIGIN),
            ansi::Mode::ColumnMode => self.deccolm(),
            ansi::Mode::Insert => self.mode.remove(TermMode::INSERT),
            ansi::Mode::BlinkingCursor => {},
        }
    }

    #[inline]
    fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>) {
        // Fallback to the last line as default.
        let bottom = bottom.unwrap_or_else(|| self.screen_lines());

        if top >= bottom {
            debug!("Invalid scrolling region: ({};{})", top, bottom);
            return;
        }

        // Bottom should be included in the range, but range end is not
        // usually included. One option would be to use an inclusive
        // range, but instead we just let the open range end be 1
        // higher.
        let start = Line(top as i32 - 1);
        let end = Line(bottom as i32);

        trace!("Setting scrolling region: ({};{})", start, end);

        let screen_lines = Line(self.screen_lines() as i32);
        self.scroll_region.start = min(start, screen_lines);
        self.scroll_region.end = min(end, screen_lines);
        self.goto(Line(0), Column(0));
    }

    #[inline]
    fn set_keypad_application_mode(&mut self) {
        trace!("Setting keypad application mode");
        self.mode.insert(TermMode::APP_KEYPAD);
    }

    #[inline]
    fn unset_keypad_application_mode(&mut self) {
        trace!("Unsetting keypad application mode");
        self.mode.remove(TermMode::APP_KEYPAD);
    }

    #[inline]
    fn set_active_charset(&mut self, index: CharsetIndex) {
        trace!("Setting active charset {:?}", index);
        self.active_charset = index;
    }

    #[inline]
    fn configure_charset(&mut self, index: CharsetIndex, charset: StandardCharset) {
        trace!("Configuring charset {:?} as {:?}", index, charset);
        self.grid.cursor.charsets[index] = charset;
    }

    #[inline]
    fn new_cmd(&mut self, session_id: &str) {
        self.new_cmd_internal(false, Some(session_id));
    }

    #[inline]
    fn start_prompt(&mut self) {
        if self.shell_state.osc_lock {
            return;
        }
        trace!("Fig start prompt");
        self.shell_state.has_seen_prompt = true;

        self.grid.cursor.template.fig_flags.insert(FigFlags::IN_PROMPT);
    }

    #[inline]
    fn end_prompt(&mut self) {
        if self.shell_state.osc_lock {
            return;
        }
        self.end_prompt_internal(false);
    }

    #[inline]
    fn pre_exec(&mut self) {
        if self.shell_state.preexec {
            return;
        }
        trace!("Fig PreExec");
        self.shell_state.preexec = true;
        self.event_proxy.send_event(Event::PreExec, &self.shell_state);
        trace!("PreExec event sent");

        let buffer = self.get_current_buffer().map(|b| b.buffer);
        // The workaround moves the start of the command into the prompt, so a
        // space there says nothing.
        let leading_space = buffer.as_deref().is_some_and(|buffer| buffer.starts_with(' '))
            && fastab_os_shim::Env::new().q_prompt_offset_workaround().is_err();

        let context = self.shell_state.get_context();
        self.shell_state.command_info = Some(CommandInfo {
            command: buffer.map(|buffer| buffer.trim().to_owned()),
            shell: context.shell.clone(),
            pid: context.pid,
            session_id: context.session_id.clone(),
            cwd: env::current_dir().ok().and_then(|p| p.to_str().map(|s| s.to_owned())),
            start_time: Some(std::time::SystemTime::now()),
            username: context.username.clone(),
            exit_code: None,
            end_time: None,
            leading_space,
        });
    }

    #[inline]
    fn dir(&mut self, directory: &std::path::Path) {
        if self.shell_state.osc_lock {
            return;
        }
        trace!("Fig dir: {:?}", directory.display());
        self.shell_state.get_mut_context().current_working_directory = Some(directory.to_path_buf());
        match env::set_current_dir(directory) {
            Ok(_) => {},
            Err(err) => tracing::error!("Failed to set current dir ({}): {}", directory.display(), err),
        }
    }

    #[inline]
    fn shell_path(&mut self, path: &std::path::Path) {
        if self.shell_state.osc_lock {
            return;
        }
        self.shell_state.get_mut_context().shell_path = Some(path.to_path_buf());
    }

    #[inline]
    fn wsl_distro(&mut self, distro: &str) {
        if self.shell_state.osc_lock {
            return;
        }
        self.shell_state.get_mut_context().wsl_distro = Some(distro.trim().into());
    }

    #[inline]
    fn exit_code(&mut self, exit_code: i32) {
        if self.shell_state.osc_lock {
            return;
        }
        trace!("Fig exit code: {exit_code}");
        if let Some(command) = &mut self.shell_state.command_info {
            command.exit_code = Some(exit_code);
            command.end_time = Some(std::time::SystemTime::now());
        }
    }

    #[inline]
    fn shell(&mut self, shell: &str) {
        if self.shell_state.osc_lock {
            return;
        }
        let shell = shell.trim().to_owned();
        trace!("Fig shell: {shell:?}");
        let shell_changed = match &self.shell_state.get_context().shell {
            Some(old_shell) => old_shell.ne(&shell),
            None => true,
        };
        self.shell_state.get_mut_context().shell = Some(shell);
        if shell_changed {
            self.event_proxy.send_event(Event::ShellChanged, &self.shell_state);
        }
    }

    #[inline]
    fn fish_suggestion_color(&mut self, color: &str) {
        if self.shell_state.osc_lock {
            return;
        }
        trace!("Fig fish suggestion color: {color:?}");

        if let Some(color_support) = self.shell_state().color_support {
            self.shell_state.fish_suggestion_color = shell_color::parse_suggestion_color_fish(color, color_support);
        }
    }

    #[inline]
    fn zsh_suggestion_color(&mut self, color: &str) {
        if self.shell_state.osc_lock {
            return;
        }
        trace!("Fig zsh suggestion color: {color:?}");

        if let Some(color_support) = self.shell_state().color_support {
            self.shell_state.zsh_autosuggestion_color = Some(shell_color::parse_suggestion_color_zsh_autosuggest(
                color,
                color_support,
            ));
        }
    }

    #[inline]
    fn fig_suggestion_color(&mut self, color: &str) {
        if self.shell_state.osc_lock || color.is_empty() {
            return;
        }
        trace!("Fig suggestion color: {color:?}");

        if let Some(color_support) = self.shell_state().color_support {
            self.shell_state.fig_autosuggestion_color = Some(shell_color::parse_suggestion_color_zsh_autosuggest(
                color,
                color_support,
            ));
        }
    }

    #[inline]
    fn nu_hint_color(&mut self, color: &str) {
        if self.shell_state.osc_lock || color.is_empty() {
            return;
        }
        trace!("Fig nu hint color: {color:?}");
        self.shell_state.nu_hint_color = Some(shell_color::parse_hint_color_nu(color));
    }

    #[inline]
    fn tty(&mut self, tty: &str) {
        if self.shell_state.osc_lock {
            return;
        }
        let tty = tty.trim().to_owned();
        trace!("Fig tty: {tty:?}");
        self.shell_state.get_mut_context().tty = Some(tty);
    }

    #[inline]
    fn pid(&mut self, pid: i32) {
        if self.shell_state.osc_lock {
            return;
        }
        trace!("Fig pid: {pid}");
        self.shell_state.get_mut_context().pid = Some(pid);
    }

    #[inline]
    fn username(&mut self, username: &str) {
        let username = username.trim().to_owned();
        trace!("Username: {username:?}");
        self.shell_state.get_mut_context().username = Some(username);
    }

    #[inline]
    fn log(&mut self, fastab_log_level: &str) {
        if self.shell_state.osc_lock {
            return;
        }
        let fastab_log_level = fastab_log_level.trim().to_owned();
        trace!("Fig log: {fastab_log_level:?}");

        self.shell_state.fastab_log_level = Some(fastab_log_level.clone());
        self.event_proxy.log_level_event(Some(fastab_log_level));
    }

    #[inline]
    fn osc_lock(&mut self, session_id: &str) {
        if let Some(local_session_id) = &self.shell_state.local_context.session_id {
            trace!(
                "OSCLock check {session_id} != {local_session_id}: {:?}",
                session_id != local_session_id
            );
            if session_id != local_session_id {
                return;
            }
        }

        self.shell_state.osc_lock = true;
    }

    #[inline]
    fn osc_unlock(&mut self, session_id: &str) {
        if let Some(local_session_id) = &self.shell_state.local_context.session_id {
            trace!(
                "OSCUnlock check {session_id} != {local_session_id}: {:?}",
                session_id != local_session_id
            );
            if session_id != local_session_id {
                return;
            }
        }

        self.shell_state.osc_lock = false;
    }
}

struct TabStops {
    tabs: Vec<bool>,
}

impl TabStops {
    #[inline]
    fn new(columns: usize) -> TabStops {
        TabStops {
            tabs: (0..columns).map(|i| i.is_multiple_of(INITIAL_TABSTOPS)).collect(),
        }
    }

    /// Remove all tabstops.
    #[inline]
    fn clear_all(&mut self) {
        self.tabs.fill(false);
    }

    /// Increase tabstop capacity.
    #[inline]
    fn resize(&mut self, columns: usize) {
        let mut index = self.tabs.len();
        self.tabs.resize_with(columns, || {
            let is_tabstop = index.is_multiple_of(INITIAL_TABSTOPS);
            index += 1;
            is_tabstop
        });
    }
}

impl Index<Column> for TabStops {
    type Output = bool;

    fn index(&self, index: Column) -> &bool {
        &self.tabs[index.0]
    }
}

impl IndexMut<Column> for TabStops {
    fn index_mut(&mut self, index: Column) -> &mut bool {
        self.tabs.index_mut(index.0)
    }
}

/// Terminal test helpers.
pub mod test {
    use unicode_width::UnicodeWidthChar;

    use super::*;
    use crate::index::Column;

    /// Construct a terminal from its content as string.
    ///
    /// A `\n` will break line and `\r\n` will break line without wrapping.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use alacritty_terminal::term::test::mock_term;
    ///
    /// // Create a terminal with the following cells:
    /// //
    /// // [h][e][l][l][o] <- WRAPLINE flag set
    /// // [:][)][ ][ ][ ]
    /// // [t][e][s][t][ ]
    /// mock_term(
    ///     "\
    ///     hello\n:)\r\ntest",
    /// );
    /// ```
    pub fn mock_term(content: &str) -> Term<()> {
        let lines: Vec<&str> = content.split('\n').collect();
        let num_cols = lines
            .iter()
            .map(|line| line.chars().filter(|c| *c != '\r').map(|c| c.width().unwrap()).sum())
            .max()
            .unwrap_or(0);

        // Create terminal with the appropriate dimensions.
        let size = SizeInfo::new(lines.len(), num_cols);
        let mut term = Term::new(size, (), 100, "1234567890".into());

        // Fill terminal with content.
        for (line, text) in lines.iter().enumerate() {
            let line = Line(line as i32);
            if !text.ends_with('\r') && line + 1 != lines.len() {
                term.grid[line][Column(num_cols - 1)].flags.insert(ShellFlags::WRAPLINE);
            }

            let mut index = 0;
            for c in text.chars().take_while(|c| *c != '\r') {
                term.grid[line][Column(index)].c = c;

                // Handle fullwidth characters.
                let width = c.width().unwrap();
                if width == 2 {
                    term.grid[line][Column(index)].flags.insert(ShellFlags::WIDE_CHAR);
                    term.grid[line][Column(index + 1)]
                        .flags
                        .insert(ShellFlags::WIDE_CHAR_SPACER);
                }

                index += width;
            }
        }

        term
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ansi::{self, CharsetIndex, Handler, StandardCharset};
    use crate::event::VoidListener;
    use crate::grid::Scroll;
    use crate::index::{Column, Point};

    #[test]
    fn a_zero_sized_tty_is_clamped_instead_of_panicking() {
        let size = SizeInfo::new(0, 0);
        assert_eq!((size.screen_lines, size.columns), (MIN_SCREEN_LINES, MIN_COLUMNS));

        let mut term = Term::new_test(size, VoidListener, 10);
        term.input('a');
        term.newline();
        term.resize(SizeInfo::new(24, 80));
        term.resize(SizeInfo::new(0, 0));
        term.input('b');
        assert_eq!(term.columns(), MIN_COLUMNS);
        assert_eq!(term.screen_lines(), MIN_SCREEN_LINES);
    }

    #[test]
    fn the_alternate_grid_exists_only_while_its_screen_is_shown() {
        let mut term = Term::new_test(SizeInfo::new(5, 10), VoidListener, 10);
        assert!(term.inactive_grid.is_none());
        term.input('p');

        term.set_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);
        assert!(term.mode.contains(TermMode::ALT_SCREEN));
        assert!(term.inactive_grid.is_some());
        // Entry clears the screen and starts at the primary cursor.
        assert_eq!(term.grid[Line(0)][Column(0)].c, ' ');
        assert_eq!(term.grid.cursor.point, Point::new(Line(0), Column(1)));
        term.goto(Line(2), Column(3));
        term.save_cursor_position();
        term.input('a');

        term.resize(SizeInfo::new(6, 12));
        assert_eq!(term.inactive_grid.as_ref().unwrap().columns(), 12);

        term.unset_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);
        assert!(!term.mode.contains(TermMode::ALT_SCREEN));
        assert!(term.inactive_grid.is_none());
        assert_eq!(term.grid[Line(0)][Column(0)].c, 'p');
        assert_eq!(term.columns(), 12);

        // The alternate screen's DECSC state survives leaving it.
        term.set_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);
        assert_eq!(term.grid[Line(2)][Column(3)].c, ' ');
        term.restore_cursor_position();
        assert_eq!(term.grid.cursor.point, Point::new(Line(2), Column(3)));

        term.reset_state();
        assert!(!term.mode.contains(TermMode::ALT_SCREEN));
        assert!(term.inactive_grid.is_none());
        assert_eq!(term.alt_saved_cursor, Cursor::default());
    }

    #[test]
    fn a_cursor_saved_on_the_alternate_screen_survives_a_smaller_window() {
        let mut term = Term::new_test(SizeInfo::new(10, 40), VoidListener, 1);
        term.swap_alt();
        term.goto(Line(9), Column(39));
        term.save_cursor_position();
        term.swap_alt();
        term.resize(SizeInfo::new(5, 20));
        term.swap_alt();
        term.restore_cursor_position();
        assert_eq!(term.grid.cursor.point, Point::new(Line(4), Column(19)));
        term.input('x');
    }

    #[test]
    fn scroll_display_page_up() {
        let size = SizeInfo::new(10, 5);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 11 lines of scrollback.
        for _ in 0..20 {
            term.newline();
        }

        // Scrollable amount to top is 11.
        term.scroll_display(Scroll::PageUp);
        assert_eq!(term.grid.display_offset(), 10);

        // Scrollable amount to top is 1.
        term.scroll_display(Scroll::PageUp);
        assert_eq!(term.grid.display_offset(), 11);

        // Scrollable amount to top is 0.
        term.scroll_display(Scroll::PageUp);
        assert_eq!(term.grid.display_offset(), 11);
    }

    #[test]
    fn scroll_display_page_down() {
        let size = SizeInfo::new(10, 5);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 11 lines of scrollback.
        for _ in 0..20 {
            term.newline();
        }

        // Change display_offset to topmost.
        term.grid_mut().scroll_display(Scroll::Top);

        // Scrollable amount to bottom is 11.
        term.scroll_display(Scroll::PageDown);
        assert_eq!(term.grid.display_offset(), 1);

        // Scrollable amount to bottom is 1.
        term.scroll_display(Scroll::PageDown);
        assert_eq!(term.grid.display_offset(), 0);

        // Scrollable amount to bottom is 0.
        term.scroll_display(Scroll::PageDown);
        assert_eq!(term.grid.display_offset(), 0);
    }

    #[test]
    fn input_line_drawing_character() {
        let size = SizeInfo::new(51, 21);
        let mut term = Term::new_test(size, VoidListener, 10_000);
        let cursor = Point::new(Line(0), Column(0));
        term.configure_charset(CharsetIndex::G0, StandardCharset::SpecialCharacterAndLineDrawing);
        term.input('a');

        assert_eq!(term.grid()[cursor].c, '▒');
    }

    #[test]
    fn clear_viewport_set_vi_cursor_into_viewport() {
        let size = SizeInfo::new(20, 10);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 10 lines of scrollback.
        for _ in 0..29 {
            term.newline();
        }

        // Change the display area and the vi cursor position.
        term.scroll_display(Scroll::Top);

        // Clear the viewport.
        term.clear_screen(ansi::ClearMode::All);

        assert_eq!(term.grid.display_offset(), 0);
    }

    #[test]
    fn clear_scrollback_set_vi_cursor_into_viewport() {
        let size = SizeInfo::new(20, 10);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 10 lines of scrollback.
        for _ in 0..29 {
            term.newline();
        }

        // Change the display area and the vi cursor position.
        term.scroll_display(Scroll::Top);

        // Clear the scrollback buffer.
        term.clear_screen(ansi::ClearMode::Saved);

        assert_eq!(term.grid.display_offset(), 0);
    }

    #[test]
    fn clear_saved_lines() {
        let size = SizeInfo::new(51, 21);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Add one line of scrollback.
        term.grid.scroll_up(&(Line(0)..Line(1)), 1);

        // Clear the history.
        term.clear_screen(ansi::ClearMode::Saved);

        // Make sure that scrolling does not change the grid.
        let mut scrolled_grid = term.grid.clone();
        scrolled_grid.scroll_display(Scroll::Top);

        // Truncate grids for comparison.
        scrolled_grid.truncate();
        term.grid.truncate();

        assert_eq!(term.grid, scrolled_grid);
    }

    #[test]
    fn grow_lines_updates_active_cursor_pos() {
        let mut size = SizeInfo::new(10, 100);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 10 lines of scrollback.
        for _ in 0..19 {
            term.newline();
        }
        assert_eq!(term.history_size(), 10);
        assert_eq!(term.grid.cursor.point, Point::new(Line(9), Column(0)));

        // Increase visible lines.
        size.screen_lines = 30;
        term.resize(size);

        assert_eq!(term.history_size(), 0);
        assert_eq!(term.grid.cursor.point, Point::new(Line(19), Column(0)));
    }

    #[test]
    fn grow_lines_updates_inactive_cursor_pos() {
        let mut size = SizeInfo::new(10, 100);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 10 lines of scrollback.
        for _ in 0..19 {
            term.newline();
        }
        assert_eq!(term.history_size(), 10);
        assert_eq!(term.grid.cursor.point, Point::new(Line(9), Column(0)));

        // Enter alt screen.
        term.set_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);

        // Increase visible lines.
        size.screen_lines = 30;
        term.resize(size);

        // Leave alt screen.
        term.unset_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);

        assert_eq!(term.history_size(), 0);
        assert_eq!(term.grid.cursor.point, Point::new(Line(19), Column(0)));
    }

    #[test]
    fn shrink_lines_updates_active_cursor_pos() {
        let mut size = SizeInfo::new(10, 100);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 10 lines of scrollback.
        for _ in 0..19 {
            term.newline();
        }
        assert_eq!(term.history_size(), 10);
        assert_eq!(term.grid.cursor.point, Point::new(Line(9), Column(0)));

        // Increase visible lines.
        size.screen_lines = 5;
        term.resize(size);

        assert_eq!(term.history_size(), 15);
        assert_eq!(term.grid.cursor.point, Point::new(Line(4), Column(0)));
    }

    #[test]
    fn shrink_lines_updates_inactive_cursor_pos() {
        let mut size = SizeInfo::new(10, 100);
        let mut term = Term::new_test(size, VoidListener, 10_000);

        // Create 10 lines of scrollback.
        for _ in 0..19 {
            term.newline();
        }
        assert_eq!(term.history_size(), 10);
        assert_eq!(term.grid.cursor.point, Point::new(Line(9), Column(0)));

        // Enter alt screen.
        term.set_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);

        // Increase visible lines.
        size.screen_lines = 5;
        term.resize(size);

        // Leave alt screen.
        term.unset_mode(ansi::Mode::SwapScreenAndSetRestoreCursor);

        assert_eq!(term.history_size(), 15);
        assert_eq!(term.grid.cursor.point, Point::new(Line(4), Column(0)));
    }

    #[test]
    fn get_current_buffer_strips_prompt_and_autosuggestion_with_8_byte_cell() {
        let mut term = Term::new_test(SizeInfo::new(10, 40), VoidListener, 1);
        term.shell("zsh");
        term.zsh_suggestion_color("fg=8");

        term.start_prompt();
        for c in "$ ".chars() {
            term.input(c);
        }
        term.end_prompt();
        term.new_cmd("test-session-123");

        for c in "git st".chars() {
            term.input(c);
        }
        let cursor_after_typed = term.grid.cursor.point;

        // Zsh autosuggestion rendered in indexed color 8 must be stripped.
        term.terminal_attribute(Attr::Foreground(Color::Indexed(8)));
        for c in "atus".chars() {
            term.input(c);
        }
        term.terminal_attribute(Attr::Reset);
        term.goto(cursor_after_typed.line, cursor_after_typed.column);

        let buf = term.get_current_buffer().expect("buffer should be present");
        assert_eq!(buf.buffer, "git st");
        assert_eq!(buf.cursor_idx, Some(6));
    }

    #[test]
    fn a_command_typed_with_a_space_in_front_is_marked() {
        for (typed, leading_space) in [("export TOKEN=x", false), (" export TOKEN=x", true)] {
            let mut term = Term::new_test(SizeInfo::new(10, 40), VoidListener, 1);
            term.start_prompt();
            for c in "$ ".chars() {
                term.input(c);
            }
            term.end_prompt();
            term.new_cmd("test-session-123");
            for c in typed.chars() {
                term.input(c);
            }
            term.pre_exec();
            let command = term.shell_state().command_info.clone().unwrap();
            assert_eq!(command.command.as_deref(), Some("export TOKEN=x"));
            assert_eq!(command.leading_space, leading_space, "{typed:?}");
        }
    }

    #[test]
    fn get_current_buffer_preserves_combining_marks_and_wide_chars() {
        let mut term = Term::new_test(SizeInfo::new(10, 40), VoidListener, 1);
        term.new_cmd("test-session-123");

        for c in "e\u{0301} 中文".chars() {
            term.input(c);
        }

        let buf = term.get_current_buffer().expect("buffer should be present");
        assert_eq!(buf.buffer, "e\u{0301} 中文");
        assert_eq!(buf.cursor_idx, Some(buf.buffer.len()));
    }

    #[test]
    fn clear_screen_above_from_line_one_clears_line_zero() {
        let mut term = Term::new_test(SizeInfo::new(5, 10), VoidListener, 1);
        term.input('x');
        term.goto(Line(1), Column(2));
        term.clear_screen(ansi::ClearMode::Above);
        assert_eq!(term.grid[Line(0)][Column(0)].c, ' ');
    }

    #[test]
    fn resize_clamps_cmd_cursor_line_when_shrinking() {
        let mut term = Term::new_test(SizeInfo::new(10, 40), VoidListener, 1);
        term.goto(Line(8), Column(5));
        term.new_cmd("test-session-123");

        term.resize(SizeInfo::new(4, 20));
        let cmd_cursor = term.shell_state().cmd_cursor.expect("cmd_cursor should remain set");
        assert!(cmd_cursor.line <= term.bottommost_line());
        assert!(cmd_cursor.column <= term.last_column());
    }

    #[test]
    fn delete_chars_and_insert_blank_preserve_left_cells_and_shift_combining_marks() {
        let mut term = Term::new_test(SizeInfo::new(2, 10), VoidListener, 1);
        term.new_cmd("test-session-123");
        for c in "abce\u{0301}z".chars() {
            term.input(c);
        }

        // Delete 'b' at column 1: combining mark on 'e' must shift left with 'e'.
        term.goto(Line(0), Column(1));
        term.delete_chars(1);
        term.goto(Line(0), Column(4));
        assert_eq!(term.get_current_buffer().unwrap().buffer, "ace\u{0301}z");

        // Insert 2 blanks at column 1: combining mark on 'e' must shift right with 'e'.
        term.goto(Line(0), Column(1));
        term.insert_blank(2);
        term.goto(Line(0), Column(6));
        assert_eq!(term.get_current_buffer().unwrap().buffer, "a  ce\u{0301}z");

        // Oversized delete_chars near right margin must never erase cells left of cursor.
        term.goto(Line(0), Column(5));
        term.delete_chars(99);
        assert_eq!(term.get_current_buffer().unwrap().buffer, "a  ce\u{0301}");
    }

    #[test]
    fn get_current_buffer_handles_right_margin_and_bottom_right_cell() {
        // 1-line, 5-column terminal: typing 5 chars fills bottom-right cell with input_needs_wrap=true.
        let mut term = Term::new_test(SizeInfo::new(1, 5), VoidListener, 1);
        term.new_cmd("test-session-123");
        for c in "abcde".chars() {
            term.input(c);
        }
        let buf = term.get_current_buffer().expect("buffer should exist");
        assert_eq!(buf.buffer, "abcde");
        assert_eq!(buf.cursor_idx, Some(5));

        // Wide CJK character ending on the exact rightmost column.
        let mut wide_term = Term::new_test(SizeInfo::new(1, 5), VoidListener, 1);
        wide_term.new_cmd("test-session-123");
        for c in "abc中".chars() {
            wide_term.input(c);
        }
        let wide_buf = wide_term.get_current_buffer().expect("wide buffer should exist");
        assert_eq!(wide_buf.buffer, "abc中");
        assert_eq!(wide_buf.cursor_idx, Some("abc中".len()));
    }
}
