//! Terminal user interface and chat state.

use std::path::Path;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph};
use ratatui::{DefaultTerminal, Frame};
use tokio::sync::mpsc;
use unicode_width::UnicodeWidthStr;

use crate::identity::Identity;
use crate::image::{self, MAX_ART_COLS, MAX_ART_ROWS};
use crate::link::{LinkEvent, Outgoing};

// A dark CRT-style palette. Images still use their own 24-bit colours.
const BG: Color = Color::Rgb(3, 8, 5);
const FG: Color = Color::Rgb(175, 235, 185);
const BRIGHT: Color = Color::Rgb(220, 255, 225);
const GREEN: Color = Color::Rgb(95, 240, 135);
const DIM: Color = Color::Rgb(88, 124, 96);
const AMBER: Color = Color::Rgb(255, 196, 95);
const CYAN: Color = Color::Rgb(125, 215, 255);
const RED: Color = Color::Rgb(255, 115, 115);

const HELP_LINES: [&str; 12] = [
    "commands",
    "  /img <path>   compress and send a PNG or JPEG image",
    "  /clear        clear the chat",
    "  /help         show this help",
    "  /quit         quit nullwave",
    "keys",
    "  Enter send · Esc clear line · PgUp/PgDn scroll · Ctrl+C quit",
    "notes",
    "  Your name is your device login user. There are no accounts.",
    "  Both devices advertise and scan. Either side can send at any time.",
    "  Images are shrunk and re-encoded small; only the small copy is sent.",
    "",
];

struct ArtCache {
    cols: u16,
    lines: Vec<Line<'static>>,
}

enum Body {
    System(String),
    Text(String),
    Image {
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
        art: Option<ArtCache>,
    },
}

struct ChatItem {
    from: String,
    mine: bool,
    body: Body,
}

impl ChatItem {
    fn system(text: impl Into<String>) -> Self {
        Self {
            from: String::new(),
            mine: false,
            body: Body::System(text.into()),
        }
    }

    fn text(from: impl Into<String>, mine: bool, text: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            mine,
            body: Body::Text(text.into()),
        }
    }

    fn image(from: impl Into<String>, mine: bool, jpeg: Vec<u8>, width: u32, height: u32) -> Self {
        Self {
            from: from.into(),
            mine,
            body: Body::Image {
                jpeg,
                width,
                height,
                art: None,
            },
        }
    }
}

pub struct App {
    identity: Identity,
    out_tx: mpsc::UnboundedSender<Outgoing>,
    events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    connected: Option<String>,
    status: String,
    input: String,
    cursor: usize,
    /// Lines scrolled up from the bottom. Zero follows new messages.
    scroll: usize,
    /// Scroll view state from the last frame, used to hold the view in place.
    last_max_scroll: usize,
    last_height: usize,
    chat_height: usize,
    items: Vec<ChatItem>,
    should_quit: bool,
}

impl App {
    pub fn new(
        identity: Identity,
        out_tx: mpsc::UnboundedSender<Outgoing>,
        events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    ) -> Self {
        let mut app = Self {
            identity,
            out_tx,
            events_rx,
            connected: None,
            status: "starting...".into(),
            input: String::new(),
            cursor: 0,
            scroll: 0,
            last_max_scroll: 0,
            last_height: 0,
            chat_height: 10,
            items: Vec::new(),
            should_quit: false,
        };
        app.items.push(ChatItem::system(
            "nullwave 0.1 — a tiny terminal radio messenger",
        ));
        app.items.push(ChatItem::system(format!(
            "this device: {} · node {}",
            app.identity.username,
            app.identity.short_id()
        )));
        app.items.push(ChatItem::system(
            "no account, no server. two devices meet as equals over Bluetooth Low Energy.",
        ));
        app.items.push(ChatItem::system(
            "type a message, or /img <path> to send a picture. /help lists commands.",
        ));
        app
    }

    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    /// Take every event the radio worker has sent so far.
    pub fn drain_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                LinkEvent::Status(status) => self.status = status,
                LinkEvent::Connected { peer } => {
                    self.connected = Some(peer.clone());
                    self.status = format!("connected to {peer}");
                    self.push_system(format!("link up with {peer}"));
                    self.scroll = 0;
                }
                LinkEvent::Disconnected { reason } => {
                    self.connected = None;
                    self.status = "looking for another device...".into();
                    self.push_system(format!("link closed ({reason}) — looking again"));
                    self.scroll = 0;
                }
                LinkEvent::Text { text } => {
                    let peer = self
                        .connected
                        .clone()
                        .unwrap_or_else(|| "peer".to_string());
                    self.push_text(peer, false, text);
                }
                LinkEvent::Image { jpeg } => {
                    let peer = self
                        .connected
                        .clone()
                        .unwrap_or_else(|| "peer".to_string());
                    match image::decode(&jpeg) {
                        Ok(img) => {
                            let (width, height) = (img.width(), img.height());
                            self.push_image(peer, false, jpeg, width, height);
                        }
                        Err(_) => self.push_system("received an image, but it could not be decoded"),
                    }
                }
                LinkEvent::Notice(note) => {
                    self.push_system(note);
                }
            }
        }
    }

    fn push_system(&mut self, text: impl Into<String>) {
        self.items.push(ChatItem::system(text));
    }

    fn push_text(&mut self, from: String, mine: bool, text: String) {
        self.items.push(ChatItem::text(from, mine, text));
    }

    fn push_image(&mut self, from: String, mine: bool, jpeg: Vec<u8>, width: u32, height: u32) {
        self.items.push(ChatItem::image(from, mine, jpeg, width, height));
    }

    fn quit(&mut self) {
        self.should_quit = true;
        let _ = self.out_tx.send(Outgoing::Shutdown);
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('q'))
        {
            self.quit();
            return;
        }
        match key.code {
            KeyCode::Enter => self.submit(),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    let prev = self.prev_boundary(self.cursor);
                    self.input.replace_range(prev..self.cursor, "");
                    self.cursor = prev;
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.input.len() {
                    let next = self.next_boundary(self.cursor);
                    self.input.replace_range(self.cursor..next, "");
                }
            }
            KeyCode::Left => {
                if self.cursor > 0 {
                    self.cursor = self.prev_boundary(self.cursor);
                }
            }
            KeyCode::Right => {
                if self.cursor < self.input.len() {
                    self.cursor = self.next_boundary(self.cursor);
                }
            }
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.len(),
            KeyCode::Esc => {
                self.input.clear();
                self.cursor = 0;
            }
            KeyCode::PageUp => {
                let step = (self.chat_height / 2).max(1);
                self.scroll = self.scroll.saturating_add(step).min(100_000);
            }
            KeyCode::PageDown => {
                let step = (self.chat_height / 2).max(1);
                self.scroll = self.scroll.saturating_sub(step);
            }
            KeyCode::Char(c) => {
                let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT);
                if !ctrl_only && !c.is_control() {
                    self.input.insert(self.cursor, c);
                    self.cursor += c.len_utf8();
                }
            }
            _ => {}
        }
    }

    fn prev_boundary(&self, index: usize) -> usize {
        self.input[..index]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_boundary(&self, index: usize) -> usize {
        self.input[index..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| index + i)
            .unwrap_or(self.input.len())
    }

    fn submit(&mut self) {
        let raw = self.input.trim().to_string();
        if raw.is_empty() {
            self.input.clear();
            self.cursor = 0;
            return;
        }
        if let Some(rest) = raw.strip_prefix('/') {
            let (command, args) = match rest.split_once(char::is_whitespace) {
                Some((command, args)) => (command, args.trim()),
                None => (rest, ""),
            };
            match command {
                "help" | "?" => {
                    self.input.clear();
                    self.cursor = 0;
                    for line in HELP_LINES {
                        self.push_system(line);
                    }
                    self.scroll = 0;
                }
                "img" | "image" => self.send_image_command(args),
                "clear" => {
                    self.items.clear();
                    self.input.clear();
                    self.cursor = 0;
                    self.scroll = 0;
                }
                "quit" | "exit" => self.quit(),
                other => {
                    self.input.clear();
                    self.cursor = 0;
                    self.push_system(format!("unknown command /{other} — try /help"));
                    self.scroll = 0;
                }
            }
            return;
        }

        let connected = self.connected.is_some();
        if !connected {
            self.push_system("not connected — message not sent. Esc clears the line; press Enter again when a peer is linked.");
            self.scroll = 0;
            return;
        }
        self.input.clear();
        self.cursor = 0;
        let _ = self.out_tx.send(Outgoing::Text(raw.clone()));
        self.push_text(self.identity.username.clone(), true, raw);
        self.scroll = 0;
    }

    fn send_image_command(&mut self, args: &str) {
        if args.is_empty() {
            self.input.clear();
            self.cursor = 0;
            self.push_system("usage: /img <path-to-png-or-jpeg>");
            self.scroll = 0;
            return;
        }
        if self.connected.is_none() {
            self.push_system("not connected — image not sent. Esc clears the line; press Enter again when a peer is linked.");
            self.scroll = 0;
            return;
        }
        let path = clean_path(args);
        match image::prepare(Path::new(&path)) {
            Ok(prepared) => {
                self.input.clear();
                self.cursor = 0;
                let from_kb = prepared.source_bytes as f64 / 1024.0;
                let to_kb = prepared.kb();
                let (width, height) = (prepared.width, prepared.height);
                let (src_width, src_height) = (prepared.source_width, prepared.source_height);
                self.push_image(
                    self.identity.username.clone(),
                    true,
                    prepared.jpeg.clone(),
                    width,
                    height,
                );
                self.push_system(format!(
                    "image compressed: {}×{} → {}×{} px, {:.0} KB → {:.1} KB (low-quality jpeg)",
                    src_width, src_height, width, height, from_kb.max(1.0), to_kb
                ));
                self.scroll = 0;
                let _ = self.out_tx.send(Outgoing::Image(prepared.jpeg));
            }
            Err(e) => {
                // Keep the input so the path can be fixed.
                self.push_system(format!("image error: {e}"));
                self.scroll = 0;
            }
        }
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let base = Style::default().bg(BG).fg(FG);
        frame.render_widget(Block::default().style(base), area);

        let [header_area, chat_area, status_area, input_area, hints_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);

        self.draw_header(frame, header_area);
        self.draw_chat(frame, chat_area);
        self.draw_status(frame, status_area);
        self.draw_input(frame, input_area);
        self.draw_hints(frame, hints_area);
    }

    fn draw_header(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        if area.width == 0 {
            return;
        }
        let right = format!(
            "you@{} · node {} ",
            self.identity.username,
            self.identity.short_id()
        );
        let left_width = 10 + 19; // badge + subtitle
        let right_width = right.width();
        let padding = usize::from(area.width).saturating_sub(left_width + right_width);
        let line = Line::from(vec![
            Span::styled(
                " NULLWAVE ",
                Style::default()
                    .fg(BG)
                    .bg(GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" p2p radio terminal", Style::default().fg(DIM)),
            Span::raw(" ".repeat(padding)),
            Span::styled(right, Style::default().fg(CYAN)),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_chat(&mut self, frame: &mut Frame, area: ratatui::layout::Rect) {
        let width = usize::from(area.width).max(1);
        let height = usize::from(area.height).max(1);
        self.chat_height = height;

        let mut lines: Vec<Line<'static>> = Vec::new();
        for item in &mut self.items {
            match &mut item.body {
                Body::System(text) => {
                    for wrapped in wrap_text(text, width.saturating_sub(4).max(8)) {
                        lines.push(Line::from(vec![
                            Span::raw("  "),
                            Span::styled(wrapped, Style::default().fg(AMBER)),
                        ]));
                    }
                }
                Body::Text(text) => {
                    let prefix = format!("{}> ", item.from);
                    let prefix_width = prefix.width();
                    let name_style = if item.mine {
                        Style::default().fg(GREEN).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
                    };
                    let text_style = Style::default().fg(if item.mine { BRIGHT } else { FG });
                    let usable = width.saturating_sub(prefix_width).max(8);
                    let wrapped = wrap_text(text, usable);
                    for (index, part) in wrapped.into_iter().enumerate() {
                        if index == 0 {
                            lines.push(Line::from(vec![
                                Span::styled(prefix.clone(), name_style),
                                Span::styled(part, text_style),
                            ]));
                        } else {
                            lines.push(Line::from(vec![
                                Span::raw(" ".repeat(prefix_width)),
                                Span::styled(part, text_style),
                            ]));
                        }
                    }
                }
                Body::Image {
                    jpeg,
                    width: img_width,
                    height: img_height,
                    art,
                } => {
                    let prefix = format!("{}> ", item.from);
                    let name_style = if item.mine {
                        Style::default().fg(GREEN).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
                    };
                    let kb = jpeg.len() as f64 / 1024.0;
                    let caption = format!(
                        "[image {}×{} px · {:.1} KB]",
                        img_width, img_height, kb
                    );
                    let text_style = Style::default().fg(AMBER);
                    let prefix_width = prefix.width();
                    let wrapped = wrap_text(&caption, width.saturating_sub(prefix_width).max(8));
                    for (index, part) in wrapped.into_iter().enumerate() {
                        if index == 0 {
                            lines.push(Line::from(vec![
                                Span::styled(prefix.clone(), name_style),
                                Span::styled(part, text_style),
                            ]));
                        } else {
                            lines.push(Line::from(vec![
                                Span::raw(" ".repeat(prefix_width)),
                                Span::styled(part, text_style),
                            ]));
                        }
                    }

                    let max_cols = (width.saturating_sub(2)).min(MAX_ART_COLS as usize) as u16;
                    let need_art = match art {
                        Some(cache) => cache.cols != max_cols,
                        None => true,
                    };
                    if need_art {
                        match image::decode(jpeg) {
                            Ok(img) => {
                                let rendered = image::render_art(&img, max_cols, MAX_ART_ROWS);
                                let mut padded: Vec<Line<'static>> = Vec::with_capacity(rendered.len());
                                for line in rendered {
                                    let mut spans = Vec::with_capacity(line.spans.len() + 1);
                                    spans.push(Span::raw("  "));
                                    spans.extend(line.spans);
                                    padded.push(Line::from(spans));
                                }
                                *art = Some(ArtCache {
                                    cols: max_cols,
                                    lines: padded,
                                });
                            }
                            Err(e) => {
                                lines.push(Line::from(vec![
                                    Span::raw("  "),
                                    Span::styled(
                                        format!("cannot show image: {e}"),
                                        Style::default().fg(RED),
                                    ),
                                ]));
                            }
                        }
                    }
                    if let Some(cache) = art {
                        lines.extend(cache.lines.iter().cloned());
                        lines.push(Line::raw(""));
                    }
                }
            }
        }

        let total = lines.len();
        let max_scroll = total.saturating_sub(height);
        // If the user is scrolled up, hold the same top line when new lines
        // arrive below. At the bottom (scroll == 0), keep following.
        if self.scroll > 0 && self.last_height == height && max_scroll > self.last_max_scroll {
            self.scroll += max_scroll - self.last_max_scroll;
        }
        let scroll = self.scroll.min(max_scroll);
        self.scroll = scroll;
        self.last_max_scroll = max_scroll;
        self.last_height = height;
        let start = max_scroll - scroll;
        let visible: Vec<Line<'static>> = lines.into_iter().skip(start).take(height).collect();
        frame.render_widget(
            Paragraph::new(Text::from(visible)).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_status(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        if area.width == 0 {
            return;
        }
        let mut spans = match &self.connected {
            Some(peer) => vec![
                Span::styled(" ● ", Style::default().fg(GREEN)),
                Span::styled(
                    format!("linked to {peer}"),
                    Style::default().fg(BRIGHT).add_modifier(Modifier::BOLD),
                ),
                Span::styled("  ·  both sides can send", Style::default().fg(DIM)),
            ],
            None => vec![
                Span::styled(" ○ ", Style::default().fg(AMBER)),
                Span::styled(self.status.clone(), Style::default().fg(DIM)),
            ],
        };
        if self.scroll > 0 {
            spans.push(Span::styled(
                format!("  [scrolled up {} lines — PgDn to follow]", self.scroll),
                Style::default().fg(AMBER),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_input(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        if area.width == 0 {
            return;
        }
        let prompt = format!(" {}@nullwave ~$ ", self.identity.username);
        let prompt_width = prompt.width();
        let prompt_style = Style::default().fg(GREEN).add_modifier(Modifier::BOLD);
        let input_style = Style::default().fg(BRIGHT);
        let line = Line::from(vec![
            Span::styled(prompt, prompt_style),
            Span::styled(self.input.clone(), input_style),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(BG)),
            area,
        );
        let before_cursor = &self.input[..self.cursor.min(self.input.len())];
        let cursor_width = before_cursor.width();
        let max_x = usize::from(area.width.saturating_sub(1));
        let x = area.x + (prompt_width + cursor_width).min(max_x) as u16;
        frame.set_cursor_position((x, area.y));
    }

    fn draw_hints(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        if area.width == 0 {
            return;
        }
        let hint = " Enter send · /img <path> send an image · /help commands · PgUp/PgDn scroll · Ctrl+C quit";
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(DIM))))
                .style(Style::default().bg(BG)),
            area,
        );
    }
}

/// Run the terminal event loop until the user quits.
pub fn run(terminal: &mut DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    loop {
        app.drain_events();
        terminal.draw(|frame| app.draw(frame))?;
        if app.should_quit() {
            return Ok(());
        }
        if event::poll(Duration::from_millis(40))? {
            match event::read()? {
                Event::Key(key) => app.on_key(key),
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
}

/// Break text into lines that fit in `width` terminal cells.
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let options = textwrap::Options::new(width.max(8)).break_words(true);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            out.push(String::new());
            continue;
        }
        let wrapped = textwrap::wrap(paragraph, &options);
        if wrapped.is_empty() {
            out.push(String::new());
        } else {
            out.extend(wrapped.into_iter().map(|line| line.into_owned()));
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Turn `/img` arguments into a file system path. Handles quotes, `~`, and
/// backslash-escaped spaces from terminal drag-and-drop.
fn clean_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(trimmed);
    let mut unescaped = String::with_capacity(unquoted.len());
    let mut chars = unquoted.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                unescaped.push(next);
            }
        } else {
            unescaped.push(c);
        }
    }
    if let Some(rest) = unescaped.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    unescaped
}

/// Width in terminal cells of a string, clamped to a `usize` count.
#[cfg(test)]
fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn test_app() -> App {
        let identity = Identity {
            username: "tester".into(),
            id: 0x1234_5678_9abc_def0,
        };
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        let (_ev_tx, ev_rx) = mpsc::unbounded_channel();
        App::new(identity, out_tx, ev_rx)
    }

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buffer.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn draws_the_welcome_screen() {
        let mut app = test_app();
        let screen = render(&mut app, 90, 24);
        assert!(screen.contains("NULLWAVE"));
        assert!(screen.contains("you@tester"));
        assert!(screen.contains("tester@nullwave ~$"));
        assert!(screen.contains("bluetooth") || screen.contains("Bluetooth"));
    }

    #[test]
    fn typing_and_sending_without_a_peer_keeps_the_text() {
        let mut app = test_app();
        for c in "hello".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.input, "hello");
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("not connected"));
    }

    #[test]
    fn renders_text_and_image_messages() {
        let mut app = test_app();
        app.connected = Some("bob".into());
        app.push_text("tester".into(), true, "hi bob, look at this".into());
        // A tiny valid JPEG from the jpeg encoder.
        let img = ::image::DynamicImage::ImageRgb8(::image::RgbImage::from_fn(40, 30, |x, y| {
            ::image::Rgb([(x * 6) as u8, (y * 8) as u8, 120])
        }));
        let mut jpeg = Vec::new();
        let mut encoder = ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 60);
        encoder.encode_image(&img).unwrap();
        app.push_image("bob".into(), false, jpeg.clone(), 40, 30);
        let screen = render(&mut app, 100, 40);
        assert!(screen.contains("tester> hi bob, look at this"));
        assert!(screen.contains("bob> [image 40×30 px"));
        assert!(screen.contains("▀"), "the image should be drawn with half blocks");
        assert!(screen.contains("linked to bob"));
    }

    #[test]
    fn help_command_lists_commands() {
        let mut app = test_app();
        app.input = "/help".into();
        app.cursor = app.input.len();
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let screen = render(&mut app, 100, 40);
        assert!(screen.contains("/img <path>"));
        assert!(screen.contains("show this help"));
    }

    #[test]
    fn scrolling_up_stays_put_when_a_new_message_arrives() {
        let mut app = test_app();
        app.connected = Some("bob".into());
        for index in 0..30 {
            app.push_text("bob".into(), false, format!("line {index}"));
        }
        let _ = render(&mut app, 80, 14);
        app.on_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
        let before = render(&mut app, 80, 14);
        assert!(before.contains("scrolled up 5 lines"));
        assert!(!before.contains("line 29"));
        app.push_text("bob".into(), false, "a new line".into());
        let after = render(&mut app, 80, 14);
        let chat_before: Vec<&str> = before.lines().skip(1).take(10).collect();
        let chat_after: Vec<&str> = after.lines().skip(1).take(10).collect();
        assert_eq!(chat_before, chat_after, "the scrolled view should not move");
        assert!(!after.contains("a new line"));
    }

    #[test]
    fn clean_path_handles_quotes_tilde_and_escapes() {
        assert_eq!(clean_path("\"/tmp/a b.png\""), "/tmp/a b.png");
        assert_eq!(clean_path("/tmp/a\\ b.png"), "/tmp/a b.png");
        assert_eq!(clean_path("'/tmp/x.jpg'"), "/tmp/x.jpg");
    }

    #[test]
    fn wrap_keeps_long_words_in_bounds() {
        let lines = wrap_text("supercalifragilisticexpialidocious", 10);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|line| display_width(line) <= 10));
    }
}
