use crate::{
    code::{
        execute::{LanguageSnippetExecutor, ProcessStatus, PtySnippetContext},
        snippet::{PtyArgs, Snippet},
    },
    markdown::{
        elements::{Line, Text},
        text::WeightedLine,
        text_style::{Color, TextStyle},
    },
    render::{
        operation::{
            AsRenderOperations, BlockLine, Pollable, PollableState, RenderAsync, RenderAsyncStartPolicy,
            RenderOperation,
        },
        properties::WindowSize,
    },
    theme::{Alignment, Margin, PtyOutputBlockStyle},
};
use portable_pty::{MasterPty, PtySize, native_pty_system};
use std::{
    fmt, io, iter, mem,
    sync::{Arc, Mutex, mpsc},
    thread,
};
use unicode_width::UnicodeWidthStr;

const DEFAULT_COLUMNS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const PTY_INPUT_QUEUE_MESSAGES: usize = 1024;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PtyFocusIndicatorState {
    Focused,
    Unfocused,
}

#[derive(Debug)]
pub(crate) struct PtyFocusIndicator {
    state: PtyFocusIndicatorState,
    key_binding: String,
}

impl PtyFocusIndicator {
    pub(crate) fn new(state: PtyFocusIndicatorState, key_binding: String) -> Self {
        Self { state, key_binding }
    }

    fn label(&self, columns: u16) -> String {
        let (state, action) = match self.state {
            PtyFocusIndicatorState::Focused => ("FOCUSED", "release"),
            PtyFocusIndicatorState::Unfocused => ("UNFOCUSED", "focus"),
        };
        let full = format!(" PTY {state} · {} to {action} ", self.key_binding);
        if full.width() <= usize::from(columns) { full } else { format!(" PTY {state} ") }
    }

    fn style(&self) -> TextStyle {
        match self.state {
            PtyFocusIndicatorState::Focused => {
                TextStyle::default().bold().fg_color(Color::Black).bg_color(Color::Yellow)
            }
            PtyFocusIndicatorState::Unfocused => {
                TextStyle::default().bold().fg_color(Color::White).bg_color(Color::DarkGrey)
            }
        }
    }
}

impl AsRenderOperations for PtyFocusIndicator {
    fn as_render_operations(&self, dimensions: &WindowSize) -> Vec<RenderOperation> {
        let line = WeightedLine::from(vec![Text::new(self.label(dimensions.columns), self.style())]);
        vec![
            RenderOperation::JumpToBottomRow { index: 0 },
            RenderOperation::RenderText { line, alignment: Alignment::Right { margin: Margin::Fixed(1) } },
        ]
    }
}

#[derive(Default, Debug)]
enum State {
    #[default]
    Initial,
    Running {
        pty: PtyMaster,
        dirty: bool,
    },
    ProcessTerminated(ProcessStatus),
    Done(ProcessStatus),
}

struct Inner {
    snippet: Snippet,
    executor: LanguageSnippetExecutor,
    parser: vt100::Parser,
    expected_size: WindowSize,
    actual_size: WindowSize,
    update_size: bool,
    standby: bool,
    interactive: bool,
    policy: RenderAsyncStartPolicy,
    state: State,
}

impl fmt::Debug for Inner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inner")
            .field("snippet", &self.snippet)
            .field("executor", &self.executor)
            .field("expected_size", &self.expected_size)
            .field("actual_size", &self.actual_size)
            .field("update_size", &self.update_size)
            .field("standby", &self.standby)
            .field("interactive", &self.interactive)
            .field("parser", &"...")
            .field("policy", &self.policy)
            .field("state", &"...")
            .finish()
    }
}

#[derive(Debug)]
pub(crate) struct PtySnippetOutputOperation {
    handle: PtySnippetHandle,
    style: PtyOutputBlockStyle,
    font_size: u8,
}

impl PtySnippetOutputOperation {
    pub(crate) fn new(handle: PtySnippetHandle, style: PtyOutputBlockStyle, font_size: u8) -> Self {
        Self { handle, style, font_size }
    }

    fn standby_row(&self, row: u16, dimensions: &WindowSize) -> Line {
        let lines = self.style.standby.as_lines();
        let start_index = (dimensions.rows / 2).saturating_sub(lines.len() as u16 / 2);
        if row < start_index || row >= start_index + lines.len() as u16 {
            Text::new("", TextStyle::default().size(self.font_size)).into()
        } else {
            let index = (row - start_index) as usize;
            let padding = usize::from(dimensions.columns / 2).saturating_sub(lines[index].width() / 2);
            let line: String = iter::repeat_n(' ', padding).chain(lines[index].chars()).collect();
            Text::new(line, self.style.style.size(self.font_size)).into()
        }
    }
}

impl AsRenderOperations for PtySnippetOutputOperation {
    fn as_render_operations(&self, dimensions: &WindowSize) -> Vec<RenderOperation> {
        let mut inner = self.handle.0.lock().unwrap();
        let dimensions = dimensions
            .shrink_rows(dimensions.rows - dimensions.rows / self.font_size as u16)
            .shrink_columns(dimensions.columns - dimensions.columns / self.font_size as u16);

        if inner.update_size && inner.expected_size != dimensions && dimensions.rows > 0 {
            inner.expected_size = dimensions;
            inner.parser.screen_mut().set_size(dimensions.rows, dimensions.columns);
        }
        if matches!(inner.state, State::Initial) {
            let mut operations = Vec::new();
            if inner.standby {
                let dimensions = inner.expected_size;
                for row in 0..dimensions.rows {
                    let line = self.standby_row(row, &dimensions);
                    operations.extend([
                        RenderOperation::RenderBlockLine(BlockLine {
                            prefix: "".into(),
                            right_padding_length: 0,
                            repeat_prefix_on_wrap: false,
                            text: line.into(),
                            block_length: dimensions.columns,
                            block_color: self.style.style.colors.background,
                            alignment: Alignment::Center {
                                minimum_margin: Default::default(),
                                minimum_size: Default::default(),
                            },
                        }),
                        RenderOperation::RenderLineBreak,
                    ]);
                }
            }
            return operations;
        }

        let screen = inner.parser.screen();
        let (rows, columns) = screen.size();
        let mut operations = vec![];
        let cursor_position = if screen.hide_cursor() { None } else { Some(screen.cursor_position()) };

        for row in 0..rows {
            let mut line = Vec::new();
            let mut current_text = String::new();
            let mut current_style = TextStyle::default();
            for column in 0..columns {
                let cell = screen.cell(row, column).expect("no cell");
                let mut style = TextStyle::from(cell).size(self.font_size);
                if style.colors.foreground.is_none() {
                    style.colors.foreground = self.style.style.colors.foreground;
                }
                if style.colors.background.is_none() {
                    style.colors.background = self.style.style.colors.background;
                }
                let (contents, style) = match cursor_position == Some((row, column)) {
                    true => {
                        let contents = cell.contents();
                        if contents.is_empty() {
                            (self.style.cursor.symbol.as_str(), style)
                        } else {
                            (contents, self.style.cursor.highlight_style)
                        }
                    }
                    false => (cell.contents(), style),
                };
                if current_style != style && !current_text.is_empty() {
                    line.push(Text::new(mem::take(&mut current_text), current_style));
                }
                current_style = style;
                if contents.is_empty() {
                    current_text.push(' ');
                } else {
                    current_text.push_str(contents);
                }
            }
            if !current_text.is_empty() {
                line.push(Text::new(current_text, current_style));
            }
            operations.extend([
                RenderOperation::RenderBlockLine(BlockLine {
                    prefix: "".into(),
                    right_padding_length: 0,
                    repeat_prefix_on_wrap: false,
                    text: line.into(),
                    block_length: columns,
                    block_color: None,
                    alignment: Alignment::Center {
                        minimum_margin: Default::default(),
                        minimum_size: Default::default(),
                    },
                }),
                RenderOperation::RenderLineBreak,
            ]);
        }
        operations
    }
}

impl RenderAsync for PtySnippetOutputOperation {
    fn pollable(&self) -> Box<dyn Pollable> {
        Box::new(OperationPollable { handle: self.handle.clone() })
    }
}

#[derive(Debug)]
struct OperationPollable {
    handle: PtySnippetHandle,
}

impl OperationPollable {
    fn spawn(ctx: PtySnippetContext, dimensions: WindowSize, handle: PtySnippetHandle) -> anyhow::Result<PtyMaster> {
        let pty_system = native_pty_system();
        let pty_size = PtySize {
            rows: dimensions.rows,
            cols: dimensions.columns,
            pixel_width: dimensions.pixels_per_column() as u16,
            pixel_height: dimensions.pixels_per_row() as u16,
        };
        let pair = pty_system.openpty(pty_size)?;
        pair.slave.spawn_command(ctx.command.clone())?;
        PtyMaster::new(pair.master, handle, ctx)
    }
}

impl Pollable for OperationPollable {
    fn poll(&mut self) -> PollableState {
        let mut inner = self.handle.0.lock().unwrap();
        let expected_size = inner.expected_size;
        let actual_size = inner.actual_size;
        inner.actual_size = expected_size;
        match &mut inner.state {
            State::Initial => match inner.executor.pty_execution_context(&inner.snippet) {
                Ok(ctx) => match Self::spawn(ctx, expected_size, self.handle.clone()) {
                    Ok(pty) => {
                        inner.state = State::Running { pty, dirty: true };
                        PollableState::Modified
                    }
                    Err(e) => {
                        inner.state = State::Done(ProcessStatus::Failure);
                        PollableState::Failed { error: format!("failed to run script: {e}") }
                    }
                },
                Err(e) => {
                    inner.state = State::Done(ProcessStatus::Failure);
                    PollableState::Failed { error: format!("failed to run script: {e}") }
                }
            },
            State::Running { dirty, pty } => {
                if actual_size != expected_size {
                    let size = PtySize {
                        rows: expected_size.rows,
                        cols: expected_size.columns,
                        pixel_width: 0,
                        pixel_height: 0,
                    };
                    let _ = pty._master.resize(size);
                }

                if mem::take(dirty) { PollableState::Modified } else { PollableState::Unmodified }
            }
            State::ProcessTerminated(status) => {
                inner.state = State::Done(*status);
                PollableState::Modified
            }
            _ => PollableState::Unmodified,
        }
    }
}

pub(crate) struct PtyMaster {
    _master: Box<dyn MasterPty>,
    input_sender: mpsc::SyncSender<Vec<u8>>,
    _ctx: PtySnippetContext,
}

impl PtyMaster {
    fn new(master: Box<dyn MasterPty>, handle: PtySnippetHandle, ctx: PtySnippetContext) -> anyhow::Result<Self> {
        let reader = master.try_clone_reader()?;
        let writer = master.take_writer()?;
        thread::spawn(|| process_output(reader, handle));
        // Writing to the pty can block if the child stops reading its stdin, and callers invoke
        // `send_input` while holding the `Inner` lock that the output thread also needs, so queue
        // input to a dedicated thread rather than writing here. The queue is bounded so a child
        // that stops reading caps queued input at the channel capacity instead of growing without
        // limit.
        let (input_sender, input_receiver) = mpsc::sync_channel(PTY_INPUT_QUEUE_MESSAGES);
        thread::spawn(move || process_input(writer, input_receiver));
        Ok(Self { _master: master, input_sender, _ctx: ctx })
    }

    fn send_input(&self, bytes: &[u8]) -> io::Result<()> {
        // Dropping input when the queue is full matches a terminal whose application stopped
        // draining stdin; erroring instead would kick the presenter out of PTY focus on what may
        // be a transient stall.
        match self.input_sender.try_send(bytes.to_vec()) {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "pty input channel is closed"))
            }
        }
    }
}

impl fmt::Debug for PtyMaster {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PtyMaster").field("master", &"...").finish()
    }
}

fn process_input(mut writer: Box<dyn io::Write + Send>, receiver: mpsc::Receiver<Vec<u8>>) {
    while let Ok(bytes) = receiver.recv() {
        if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
            break;
        }
    }
}

fn process_output(mut reader: Box<dyn io::Read>, handle: PtySnippetHandle) {
    let mut input_buffer = [0; 1024];
    let status = loop {
        let Ok(bytes_read) = reader.read(&mut input_buffer) else {
            break ProcessStatus::Failure;
        };
        if bytes_read == 0 {
            break ProcessStatus::Success;
        }
        let bytes = &input_buffer[..bytes_read];
        let mut inner = handle.0.lock().unwrap();
        inner.parser.process(bytes);
        if let State::Running { dirty, .. } = &mut inner.state {
            *dirty = true;
        };
    };
    handle.0.lock().unwrap().state = State::ProcessTerminated(status);
}

impl From<&vt100::Cell> for TextStyle {
    fn from(cell: &vt100::Cell) -> Self {
        let mut style = TextStyle::default();
        if cell.bold() {
            style = style.bold();
        }
        if cell.italic() {
            style = style.italics();
        }
        if cell.underline() {
            style = style.underlined();
        }
        style.colors.foreground = parse_color(cell.fgcolor());
        style.colors.background = parse_color(cell.bgcolor());
        style
    }
}

fn parse_color(color: vt100::Color) -> Option<Color> {
    match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(value) => Color::from_8bit(value),
        vt100::Color::Rgb(r, g, b) => Some(Color::Rgb { r, g, b }),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PtySnippetHandle(Arc<Mutex<Inner>>);

impl PtySnippetHandle {
    pub(crate) fn new(
        snippet: Snippet,
        executor: LanguageSnippetExecutor,
        policy: RenderAsyncStartPolicy,
        args: PtyArgs,
    ) -> Self {
        let expected_size = WindowSize {
            columns: args.columns.unwrap_or(DEFAULT_COLUMNS),
            rows: args.rows.unwrap_or(DEFAULT_ROWS),
            height: 0,
            width: 0,
        };
        let update_size = args.columns.is_none() || args.rows.is_none();
        let parser = vt100::Parser::new(expected_size.rows, expected_size.columns, 1000);
        let inner = Inner {
            snippet,
            executor,
            parser,
            expected_size,
            actual_size: expected_size,
            update_size,
            standby: args.standby,
            interactive: args.interactive,
            state: Default::default(),
            policy,
        };
        Self(Arc::new(Mutex::new(inner)))
    }

    pub(crate) fn snippet(&self) -> Snippet {
        self.0.lock().unwrap().snippet.clone()
    }

    pub(crate) fn process_status(&self) -> Option<ProcessStatus> {
        match &self.0.lock().unwrap().state {
            State::Initial => None,
            State::Running { .. } => Some(ProcessStatus::Running),
            State::ProcessTerminated(status) | State::Done(status) => Some(*status),
        }
    }

    pub(crate) fn interactive(&self) -> bool {
        self.0.lock().unwrap().interactive
    }

    pub(crate) fn send_input(&self, bytes: &[u8]) -> io::Result<()> {
        let mut inner = self.0.lock().unwrap();
        match &mut inner.state {
            State::Running { pty, .. } => pty.send_input(bytes),
            _ => Err(io::Error::new(io::ErrorKind::BrokenPipe, "pty snippet is not running")),
        }
    }

    pub(crate) fn is_same_instance(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug)]
pub(crate) struct RunPtySnippetTrigger(PtySnippetHandle);

impl RunPtySnippetTrigger {
    pub(crate) fn new(handle: PtySnippetHandle) -> Self {
        Self(handle)
    }
}

impl AsRenderOperations for RunPtySnippetTrigger {
    fn as_render_operations(&self, _dimensions: &WindowSize) -> Vec<RenderOperation> {
        vec![]
    }
}

impl RenderAsync for RunPtySnippetTrigger {
    fn pollable(&self) -> Box<dyn Pollable> {
        Box::new(OperationPollable { handle: self.0.clone() })
    }

    fn start_policy(&self) -> RenderAsyncStartPolicy {
        self.0.0.lock().unwrap().policy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::{
        execute::SnippetExecutor,
        snippet::{SnippetAttributes, SnippetLanguage},
    };
    use rstest::rstest;

    #[rstest]
    #[case::focused(
        PtyFocusIndicatorState::Focused,
        80,
        " PTY FOCUSED · <c-g> to release ",
        TextStyle::default().bold().fg_color(Color::Black).bg_color(Color::Yellow)
    )]
    #[case::unfocused(
        PtyFocusIndicatorState::Unfocused,
        80,
        " PTY UNFOCUSED · <c-g> to focus ",
        TextStyle::default().bold().fg_color(Color::White).bg_color(Color::DarkGrey)
    )]
    #[case::compact(
        PtyFocusIndicatorState::Focused,
        20,
        " PTY FOCUSED ",
        TextStyle::default().bold().fg_color(Color::Black).bg_color(Color::Yellow)
    )]
    fn pty_focus_indicator(
        #[case] state: PtyFocusIndicatorState,
        #[case] columns: u16,
        #[case] expected: &str,
        #[case] expected_style: TextStyle,
    ) {
        let indicator = PtyFocusIndicator::new(state, "<c-g>".into());
        let dimensions = WindowSize { columns, rows: 24, width: 0, height: 0 };
        let operations = indicator.as_render_operations(&dimensions);
        let [RenderOperation::JumpToBottomRow { index }, RenderOperation::RenderText { line, alignment }] =
            operations.as_slice()
        else {
            panic!("unexpected indicator operations: {operations:?}");
        };
        assert_eq!(*index, 0);
        assert_eq!(line, &WeightedLine::from(vec![Text::new(expected, expected_style)]));
        assert_eq!(*alignment, Alignment::Right { margin: Margin::Fixed(1) });
    }

    #[test]
    fn send_input_requires_running_process() {
        let snippet = Snippet {
            contents: "echo hi".into(),
            language: SnippetLanguage::Bash,
            attributes: SnippetAttributes::default(),
        };
        let executor = SnippetExecutor::default();
        let language_executor = executor
            .language_executor(&SnippetLanguage::Bash, &Default::default(), Default::default())
            .expect("failed to create executor");
        let handle =
            PtySnippetHandle::new(snippet, language_executor, RenderAsyncStartPolicy::OnDemand, Default::default());
        let error = handle.send_input(b"echo hi\r").expect_err("expected not-running pty to fail");
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
