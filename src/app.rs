//! App-style terminal user interface and chat state.
//!
//! The screen looks like a terminal but works like a small messaging app:
//! a top bar, a status line, a message log, a message box with a send button,
//! and clickable panels for images, help, info and clearing the chat.

use std::path::Path;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use ratatui::{DefaultTerminal, Frame};
use tokio::sync::mpsc;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::identity::Identity;
use crate::image::{self, MAX_ART_COLS, MAX_ART_ROWS};
use crate::link::{LinkEvent, Outgoing};

// A dark CRT-style palette. Images still use their own 24-bit colours.
const BG: Color = Color::Rgb(3, 8, 5);
const PANEL_BG: Color = Color::Rgb(7, 14, 10);
const FG: Color = Color::Rgb(175, 235, 185);
const BRIGHT: Color = Color::Rgb(220, 255, 225);
const GREEN: Color = Color::Rgb(95, 240, 135);
const DIM: Color = Color::Rgb(88, 124, 96);
const LINE: Color = Color::Rgb(36, 72, 46);
const AMBER: Color = Color::Rgb(255, 196, 95);
const CYAN: Color = Color::Rgb(125, 215, 255);
const RED: Color = Color::Rgb(255, 115, 115);

const MAX_LABEL_COLS: usize = 14;
const BLINK_MS: u64 = 530;
const HELP_PREF_WIDTH: u16 = 70;
const INFO_PREF_WIDTH: u16 = 68;
const CLEAR_PREF_WIDTH: u16 = 60;
const IMAGE_PREF_WIDTH: u16 = 66;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Input,
    Send,
    Image,
    Clear,
    Info,
    Help,
}

impl Focus {
    fn next(self) -> Self {
        match self {
            Focus::Input => Focus::Send,
            Focus::Send => Focus::Image,
            Focus::Image => Focus::Clear,
            Focus::Clear => Focus::Info,
            Focus::Info => Focus::Help,
            Focus::Help => Focus::Input,
        }
    }

    fn prev(self) -> Self {
        match self {
            Focus::Input => Focus::Help,
            Focus::Help => Focus::Info,
            Focus::Info => Focus::Clear,
            Focus::Clear => Focus::Image,
            Focus::Image => Focus::Send,
            Focus::Send => Focus::Input,
        }
    }
}

/// A clickable or focusable area from the last frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Input,
    Send,
    Image,
    Clear,
    Info,
    Help,
    ClosePanel,
    ImagePath,
    ImageSend,
    ImageCancel,
    ClearConfirm,
    ClearCancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClearFocus {
    Cancel,
    Clear,
}

impl ClearFocus {
    fn toggle(self) -> Self {
        match self {
            ClearFocus::Cancel => ClearFocus::Clear,
            ClearFocus::Clear => ClearFocus::Cancel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageFocus {
    Path,
    Send,
    Cancel,
}

impl ImageFocus {
    fn next(self) -> Self {
        match self {
            ImageFocus::Path => ImageFocus::Send,
            ImageFocus::Send => ImageFocus::Cancel,
            ImageFocus::Cancel => ImageFocus::Path,
        }
    }

    fn prev(self) -> Self {
        match self {
            ImageFocus::Path => ImageFocus::Cancel,
            ImageFocus::Cancel => ImageFocus::Send,
            ImageFocus::Send => ImageFocus::Path,
        }
    }
}

#[derive(Default, Clone)]
struct TextField {
    text: String,
    cursor: usize,
}

impl TextField {
    fn new() -> Self {
        Self::default()
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    fn insert_char(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    fn insert_str(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            let prev = prev_boundary(&self.text, self.cursor);
            self.text.replace_range(prev..self.cursor, "");
            self.cursor = prev;
        }
    }

    fn delete(&mut self) {
        if self.cursor < self.text.len() {
            let next = next_boundary(&self.text, self.cursor);
            self.text.replace_range(self.cursor..next, "");
        }
    }

    fn left(&mut self) {
        if self.cursor > 0 {
            self.cursor = prev_boundary(&self.text, self.cursor);
        }
    }

    fn right(&mut self) {
        if self.cursor < self.text.len() {
            self.cursor = next_boundary(&self.text, self.cursor);
        }
    }

    fn home(&mut self) {
        self.cursor = 0;
    }

    fn end(&mut self) {
        self.cursor = self.text.len();
    }
}

struct ImagePanel {
    path: TextField,
    error: Option<String>,
    focus: ImageFocus,
}

impl ImagePanel {
    fn new() -> Self {
        Self {
            path: TextField::new(),
            error: None,
            focus: ImageFocus::Path,
        }
    }
}

enum Panel {
    Help,
    Info,
    Clear { focus: ClearFocus },
    Image(ImagePanel),
}

struct ArtCache {
    cols: u16,
    lines: Vec<Line<'static>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mine,
    Peer,
    System,
    Error,
}

enum Body {
    Text(String),
    Image {
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
        art: Option<ArtCache>,
    },
}

struct ChatItem {
    kind: Kind,
    from: String,
    body: Body,
}

impl ChatItem {
    fn text(kind: Kind, from: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            kind,
            from: from.into(),
            body: Body::Text(text.into()),
        }
    }

    fn image(
        kind: Kind,
        from: impl Into<String>,
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            kind,
            from: from.into(),
            body: Body::Image {
                jpeg,
                width,
                height,
                art: None,
            },
        }
    }
}

struct InfoData {
    device: String,
    node_id: String,
    adv_name: String,
    link: String,
    radio: String,
    messages: String,
    images: String,
}

struct ImageSnapshot {
    path: TextField,
    error: Option<String>,
    focus: ImageFocus,
}

enum PanelView {
    Help,
    Info,
    Clear(ClearFocus),
    Image(ImageSnapshot),
}

pub struct App {
    identity: Identity,
    out_tx: mpsc::UnboundedSender<Outgoing>,
    events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    connected: Option<String>,
    status: String,
    input: TextField,
    focus: Focus,
    panel: Option<Panel>,
    /// Scroll position inside the open Help or Info panel.
    panel_scroll: usize,
    panel_max_scroll: usize,
    /// Lines scrolled up from the bottom. Zero follows new messages.
    scroll: usize,
    /// Scroll view state from the last frame, used to hold the view in place.
    last_max_scroll: usize,
    last_height: usize,
    chat_height: usize,
    items: Vec<ChatItem>,
    hits: Vec<(Rect, Hit)>,
    blink_on: bool,
    last_blink: Instant,
    radio_dead: bool,
    should_quit: bool,
}

impl App {
    pub fn new(
        identity: Identity,
        out_tx: mpsc::UnboundedSender<Outgoing>,
        events_rx: mpsc::UnboundedReceiver<LinkEvent>,
    ) -> Self {
        Self {
            identity,
            out_tx,
            events_rx,
            connected: None,
            status: "starting Bluetooth...".into(),
            input: TextField::new(),
            focus: Focus::Input,
            panel: None,
            panel_scroll: 0,
            panel_max_scroll: 0,
            scroll: 0,
            last_max_scroll: 0,
            last_height: 0,
            chat_height: 10,
            items: Vec::new(),
            hits: Vec::new(),
            blink_on: true,
            last_blink: Instant::now(),
            radio_dead: false,
            should_quit: false,
        }
    }

    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    /// Toggle the cursor block every half second or so.
    pub fn tick(&mut self) {
        if self.last_blink.elapsed() >= Duration::from_millis(BLINK_MS) {
            self.blink_on = !self.blink_on;
            self.last_blink = Instant::now();
        }
    }

    /// Take every event the radio worker has sent so far.
    pub fn drain_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                LinkEvent::Status(status) => {
                    let fatal = status.starts_with("radio thread failed")
                        || status.starts_with("bad service filter");
                    if fatal && !self.radio_dead {
                        self.radio_dead = true;
                        self.push_error(format!(
                            "radio: {status}. open INFO for details, or run nullwave --check."
                        ));
                        self.scroll = 0;
                    }
                    self.status = status;
                }
                LinkEvent::Connected { peer } => {
                    self.connected = Some(peer.clone());
                    self.status = format!("linked with {peer}");
                    self.push_system(format!("link up with {peer}"));
                    self.scroll = 0;
                }
                LinkEvent::Disconnected { reason } => {
                    self.connected = None;
                    self.status = "looking for another Nullwave device...".into();
                    self.push_system(format!("link closed ({reason}) — searching again"));
                    self.scroll = 0;
                }
                LinkEvent::Text { text } => {
                    let peer = self
                        .connected
                        .clone()
                        .unwrap_or_else(|| "peer".to_string());
                    self.push_peer_text(peer, text);
                }
                LinkEvent::Image { jpeg } => {
                    let peer = self
                        .connected
                        .clone()
                        .unwrap_or_else(|| "peer".to_string());
                    match image::decode(&jpeg) {
                        Ok(img) => {
                            let (width, height) = (img.width(), img.height());
                            self.items.push(ChatItem::image(Kind::Peer, peer, jpeg, width, height));
                        }
                        Err(_) => {
                            self.push_error("received an image, but it could not be decoded");
                        }
                    }
                }
                LinkEvent::Notice(note) => {
                    self.push_system(note);
                }
            }
        }
    }

    fn push_system(&mut self, text: impl Into<String>) {
        self.items.push(ChatItem::text(Kind::System, "", text));
    }

    fn push_error(&mut self, text: impl Into<String>) {
        self.items.push(ChatItem::text(Kind::Error, "", text));
    }

    fn push_mine_text(&mut self, text: String) {
        self.items.push(ChatItem::text(
            Kind::Mine,
            self.identity.username.clone(),
            text,
        ));
    }

    fn push_peer_text(&mut self, peer: String, text: String) {
        self.items.push(ChatItem::text(Kind::Peer, peer, text));
    }

    fn quit(&mut self) {
        self.should_quit = true;
        let _ = self.out_tx.send(Outgoing::Shutdown);
    }

    fn radio_failed(&self) -> bool {
        let lower = self.status.to_ascii_lowercase();
        [
            "radio thread failed",
            "bad service filter",
            "bluetooth unavailable",
            "bluetooth is not answering",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }

    fn scan_only(&self) -> bool {
        let lower = self.status.to_ascii_lowercase();
        lower.contains("scan-only") || lower.contains("scanning to connect instead")
    }

    fn status_word(&self) -> (&'static str, Color) {
        if self.connected.is_some() {
            ("READY", GREEN)
        } else if self.radio_failed() {
            ("RADIO ERROR", RED)
        } else if self.scan_only() {
            ("SCAN ONLY", AMBER)
        } else {
            ("SEARCHING", AMBER)
        }
    }

    fn link_word(&self) -> &'static str {
        if self.connected.is_some() {
            "LINKED"
        } else if self.radio_failed() {
            "RADIO ERROR"
        } else if self.scan_only() {
            "SCAN ONLY"
        } else {
            "SCANNING"
        }
    }

    fn open_panel(&mut self, panel: Panel) {
        self.panel = Some(panel);
        self.panel_scroll = 0;
        self.panel_max_scroll = 0;
        self.focus = Focus::Input;
    }

    fn open_image_panel(&mut self) {
        self.open_panel(Panel::Image(ImagePanel::new()));
    }

    fn close_panel(&mut self) {
        self.panel = None;
        self.panel_scroll = 0;
        self.panel_max_scroll = 0;
        self.focus = Focus::Input;
    }

    fn confirm_clear(&mut self) {
        self.items.clear();
        self.scroll = 0;
        self.last_max_scroll = 0;
        self.last_height = 0;
        self.panel = None;
        self.panel_scroll = 0;
        self.panel_max_scroll = 0;
        self.focus = Focus::Input;
    }

    fn scroll_up(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_add(lines).min(100_000);
    }

    fn scroll_down(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_sub(lines);
    }

    fn activate_focus(&mut self) {
        match self.focus {
            Focus::Input => {}
            Focus::Send => {
                self.focus = Focus::Input;
                self.submit_message();
            }
            Focus::Image => {
                self.focus = Focus::Input;
                self.open_image_panel();
            }
            Focus::Clear => {
                self.focus = Focus::Input;
                self.open_panel(Panel::Clear {
                    focus: ClearFocus::Cancel,
                });
            }
            Focus::Info => {
                self.focus = Focus::Input;
                self.open_panel(Panel::Info);
            }
            Focus::Help => {
                self.focus = Focus::Input;
                self.open_panel(Panel::Help);
            }
        }
    }

    fn submit_message(&mut self) {
        if self.input.text.trim().is_empty() {
            self.input.clear();
            return;
        }
        if self.connected.is_none() {
            self.push_error(
                "not linked — message not sent. it stays in the box; press Enter again when the other device is found.",
            );
            self.scroll = 0;
            return;
        }
        let text = self.input.text.trim().to_string();
        if self.out_tx.send(Outgoing::Text(text.clone())).is_err() {
            self.push_error(
                "the radio worker is not running — message not sent. run nullwave --check and restart nullwave.",
            );
            self.scroll = 0;
            return;
        }
        self.input.clear();
        self.push_mine_text(text);
        self.scroll = 0;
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
        if self.panel.is_some() {
            self.on_panel_key(key);
            return;
        }
        match key.code {
            KeyCode::Tab => {
                self.focus = self.focus.next();
                return;
            }
            KeyCode::BackTab => {
                self.focus = self.focus.prev();
                return;
            }
            KeyCode::PageUp => {
                let step = (self.chat_height / 2).max(1);
                self.scroll_up(step);
                return;
            }
            KeyCode::PageDown => {
                let step = (self.chat_height / 2).max(1);
                self.scroll_down(step);
                return;
            }
            _ => {}
        }
        if self.focus != Focus::Input {
            match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => self.activate_focus(),
                KeyCode::Esc => self.focus = Focus::Input,
                KeyCode::Char(c) => {
                    let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT);
                    if !ctrl_only && !c.is_control() {
                        self.focus = Focus::Input;
                        self.input.insert_char(c);
                    }
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Enter => self.submit_message(),
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left => self.input.left(),
            KeyCode::Right => self.input.right(),
            KeyCode::Home => self.input.home(),
            KeyCode::End => self.input.end(),
            KeyCode::Esc => self.input.clear(),
            KeyCode::Char(c) => {
                let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT);
                if !ctrl_only && !c.is_control() {
                    self.input.insert_char(c);
                }
            }
            _ => {}
        }
    }

    fn on_panel_key(&mut self, key: KeyEvent) {
        match self.panel.as_ref() {
            Some(Panel::Help) | Some(Panel::Info) => match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => self.close_panel(),
                KeyCode::Up => {
                    self.panel_scroll = self.panel_scroll.saturating_sub(1);
                }
                KeyCode::Down => {
                    self.panel_scroll = self
                        .panel_scroll
                        .saturating_add(1)
                        .min(self.panel_max_scroll);
                }
                KeyCode::PageUp => {
                    self.panel_scroll = self.panel_scroll.saturating_sub(6);
                }
                KeyCode::PageDown => {
                    self.panel_scroll = self
                        .panel_scroll
                        .saturating_add(6)
                        .min(self.panel_max_scroll);
                }
                KeyCode::Home => self.panel_scroll = 0,
                KeyCode::End => self.panel_scroll = self.panel_max_scroll,
                _ => {}
            },
            Some(Panel::Clear { .. }) => {
                let mut action: Option<bool> = None;
                if let Some(Panel::Clear { focus }) = self.panel.as_mut() {
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('q') => action = Some(false),
                        KeyCode::Tab | KeyCode::BackTab => *focus = focus.toggle(),
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            action = Some(*focus == ClearFocus::Clear)
                        }
                        _ => {}
                    }
                }
                match action {
                    Some(true) => self.confirm_clear(),
                    Some(false) => self.close_panel(),
                    None => {}
                }
            }
            Some(Panel::Image(_)) => {
                let mut close = false;
                let mut send = false;
                if let Some(Panel::Image(img)) = self.panel.as_mut() {
                    match key.code {
                        KeyCode::Esc => close = true,
                        KeyCode::Tab => img.focus = img.focus.next(),
                        KeyCode::BackTab => img.focus = img.focus.prev(),
                        KeyCode::Enter => {
                            if img.focus == ImageFocus::Cancel {
                                close = true;
                            } else {
                                send = true;
                            }
                        }
                        KeyCode::Char(' ') if img.focus != ImageFocus::Path => {
                            if img.focus == ImageFocus::Send {
                                send = true;
                            } else {
                                close = true;
                            }
                        }
                        KeyCode::Backspace if img.focus == ImageFocus::Path => {
                            img.path.backspace();
                            img.error = None;
                        }
                        KeyCode::Delete if img.focus == ImageFocus::Path => {
                            img.path.delete();
                            img.error = None;
                        }
                        KeyCode::Left if img.focus == ImageFocus::Path => img.path.left(),
                        KeyCode::Right if img.focus == ImageFocus::Path => img.path.right(),
                        KeyCode::Home if img.focus == ImageFocus::Path => img.path.home(),
                        KeyCode::End if img.focus == ImageFocus::Path => img.path.end(),
                        KeyCode::Char(c) => {
                            let ctrl_only = key.modifiers.contains(KeyModifiers::CONTROL)
                                && !key.modifiers.contains(KeyModifiers::ALT);
                            if !ctrl_only && !c.is_control() {
                                if img.focus != ImageFocus::Path {
                                    img.focus = ImageFocus::Path;
                                }
                                img.path.insert_char(c);
                                img.error = None;
                            }
                        }
                        _ => {}
                    }
                }
                if close {
                    self.close_panel();
                } else if send {
                    self.send_image_from_panel();
                }
            }
            None => {}
        }
    }

    pub fn on_paste(&mut self, text: String) {
        let clean: String = text
            .chars()
            .map(|c| match c {
                '\r' | '\n' | '\t' => ' ',
                c => c,
            })
            .collect();
        if clean.is_empty() {
            return;
        }
        if let Some(panel) = self.panel.as_mut() {
            if let Panel::Image(img) = panel {
                if img.focus != ImageFocus::Path {
                    img.focus = ImageFocus::Path;
                }
                img.path.insert_str(&clean);
                img.error = None;
            }
            return;
        }
        if self.focus != Focus::Input {
            self.focus = Focus::Input;
        }
        self.input.insert_str(&clean);
    }

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self
                    .hits
                    .iter()
                    .rev()
                    .find(|(rect, _)| rect_has(*rect, mouse.column, mouse.row))
                    .map(|(_, hit)| *hit);
                if let Some(hit) = hit {
                    self.click(hit);
                }
            }
            MouseEventKind::ScrollUp => {
                if self.panel.is_none() {
                    self.scroll_up(3);
                } else if matches!(self.panel.as_ref(), Some(Panel::Help) | Some(Panel::Info)) {
                    self.panel_scroll = self.panel_scroll.saturating_sub(3);
                }
            }
            MouseEventKind::ScrollDown => {
                if self.panel.is_none() {
                    self.scroll_down(3);
                } else if matches!(self.panel.as_ref(), Some(Panel::Help) | Some(Panel::Info)) {
                    self.panel_scroll = self
                        .panel_scroll
                        .saturating_add(3)
                        .min(self.panel_max_scroll);
                }
            }
            _ => {}
        }
    }

    fn click(&mut self, hit: Hit) {
        if self.panel.is_some() {
            match hit {
                Hit::ClosePanel => self.close_panel(),
                Hit::ImagePath => {
                    if let Some(Panel::Image(img)) = self.panel.as_mut() {
                        img.focus = ImageFocus::Path;
                    }
                }
                Hit::ImageSend => {
                    if matches!(self.panel, Some(Panel::Image(_))) {
                        self.send_image_from_panel();
                    }
                }
                Hit::ImageCancel => {
                    if matches!(self.panel, Some(Panel::Image(_))) {
                        self.close_panel();
                    }
                }
                Hit::ClearCancel => {
                    if matches!(self.panel, Some(Panel::Clear { .. })) {
                        self.close_panel();
                    }
                }
                Hit::ClearConfirm => {
                    if matches!(self.panel, Some(Panel::Clear { .. })) {
                        self.confirm_clear();
                    }
                }
                _ => {}
            }
            return;
        }
        match hit {
            Hit::Input => self.focus = Focus::Input,
            Hit::Send => {
                self.focus = Focus::Input;
                self.submit_message();
            }
            Hit::Image => {
                self.focus = Focus::Input;
                self.open_image_panel();
            }
            Hit::Clear => {
                self.focus = Focus::Input;
                self.open_panel(Panel::Clear {
                    focus: ClearFocus::Cancel,
                });
            }
            Hit::Info => {
                self.focus = Focus::Input;
                self.open_panel(Panel::Info);
            }
            Hit::Help => {
                self.focus = Focus::Input;
                self.open_panel(Panel::Help);
            }
            _ => {}
        }
    }

    fn send_image_from_panel(&mut self) {
        let Some(Panel::Image(mut img)) = self.panel.take() else {
            return;
        };
        let trimmed = img.path.text.trim().to_string();
        let result = if trimmed.is_empty() {
            Err("enter a path to a PNG or JPEG file".to_string())
        } else if self.connected.is_none() {
            Err("not linked — try again when the other device is found".to_string())
        } else {
            let path = clean_path(&trimmed);
            image::prepare(Path::new(&path))
        };
        match result {
            Ok(prepared) => {
                let (width, height) = (prepared.width, prepared.height);
                if self.out_tx.send(Outgoing::Image(prepared.jpeg.clone())).is_err() {
                    img.error = Some(
                        "the radio worker is not running — image not sent. run nullwave --check and restart nullwave."
                            .to_string(),
                    );
                    img.focus = ImageFocus::Path;
                    self.panel = Some(Panel::Image(img));
                    return;
                }
                self.items.push(ChatItem::image(
                    Kind::Mine,
                    self.identity.username.clone(),
                    prepared.jpeg,
                    width,
                    height,
                ));
                self.focus = Focus::Input;
                self.scroll = 0;
            }
            Err(error) => {
                img.error = Some(error);
                img.focus = ImageFocus::Path;
                self.panel = Some(Panel::Image(img));
            }
        }
    }

    fn info_data(&self) -> InfoData {
        let mut sent_text = 0usize;
        let mut recv_text = 0usize;
        let mut sent_images = 0usize;
        let mut recv_images = 0usize;
        for item in &self.items {
            match (item.kind, &item.body) {
                (Kind::Mine, Body::Text(_)) => sent_text += 1,
                (Kind::Peer, Body::Text(_)) => recv_text += 1,
                (Kind::Mine, Body::Image { .. }) => sent_images += 1,
                (Kind::Peer, Body::Image { .. }) => recv_images += 1,
                _ => {}
            }
        }
        InfoData {
            device: self.identity.username.clone(),
            node_id: format!("{:016x}", self.identity.id),
            adv_name: self.identity.adv_name(),
            link: match &self.connected {
                Some(peer) => format!("LINKED TO {}", peer.to_uppercase()),
                None => "SEARCHING — NO PEER YET".to_string(),
            },
            radio: self.status.clone(),
            messages: format!("{sent_text} SENT · {recv_text} RECEIVED"),
            images: format!("{sent_images} SENT · {recv_images} RECEIVED"),
        }
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        self.hits.clear();
        let base = Style::default().bg(BG).fg(FG);
        frame.render_widget(Block::default().style(base), area);

        if area.height >= 20 {
            let [top_area, rule1, status_area, chat_area, rule2, label_area, entry_area, actions_area, note_area] =
                Layout::vertical([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(3),
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(3),
                    Constraint::Length(1),
                    Constraint::Length(1),
                ])
                .areas(area);
            self.draw_topbar(frame, top_area);
            draw_rule(frame, rule1);
            self.draw_chat(frame, chat_area);
            self.draw_status(frame, status_area);
            draw_rule(frame, rule2);
            self.draw_input_label(frame, label_area);
            self.draw_entry(frame, entry_area);
            self.draw_actions(frame, actions_area);
            self.draw_note(frame, note_area);
        } else if area.height >= 13 {
            // Compact layout for medium terminals: keep the message box and
            // action buttons, drop the label, footer note and second rule.
            let [top_area, rule1, status_area, chat_area, entry_area, actions_area] =
                Layout::vertical([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(2),
                    Constraint::Length(3),
                    Constraint::Length(1),
                ])
                .areas(area);
            self.draw_topbar(frame, top_area);
            draw_rule(frame, rule1);
            self.draw_chat(frame, chat_area);
            self.draw_status(frame, status_area);
            self.draw_entry(frame, entry_area);
            self.draw_actions(frame, actions_area);
        } else {
            // Minimal layout for very short terminals: the message box stays
            // visible, with the chat log above it.
            let [top_area, status_area, chat_area, entry_area] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(3),
            ])
            .areas(area);
            self.draw_topbar(frame, top_area);
            self.draw_chat(frame, chat_area);
            self.draw_status(frame, status_area);
            self.draw_entry(frame, entry_area);
        }
        if self.panel.is_some() {
            self.draw_panel(frame, area);
        }
    }

    fn draw_topbar(&mut self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let brand_w = " NULLWAVE ".width();
        let tag = "P2P MESSENGER";
        let tag_w = tag.width();
        let host = format!("{} :: {}", self.identity.adv_name(), self.link_word());
        let host_w = host.width();
        let info_label = "[ INFO ]";
        let help_label = "[ HELP ]";
        let info_w = info_label.width();
        let help_w = help_label.width();
        let gap = 2usize;

        let mut show_star = true;
        let mut show_host = true;
        let mut show_tag = true;
        let left_end = |tag: bool| brand_w + if tag { 1 + tag_w } else { 0 };
        let right_w = |host: bool, star: bool| {
            (if host { host_w + 2 } else { 0 })
                + info_w
                + gap
                + help_w
                + if star { 3 } else { 0 }
        };
        let fits = |tag: bool, host: bool, star: bool| {
            left_end(tag) + 1 + right_w(host, star) <= width.saturating_sub(1)
        };
        if !fits(true, true, true) {
            show_star = false;
        }
        if !fits(true, true, show_star) {
            show_host = false;
        }
        if !fits(true, show_host, show_star) {
            show_tag = false;
        }
        let l_end = left_end(show_tag).min(width);
        let r_w = right_w(show_host, show_star);
        let desired_start = width.saturating_sub(1 + r_w);
        let right_start = desired_start.max(l_end.saturating_add(1));

        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::styled(
            " NULLWAVE ",
            Style::default()
                .fg(BG)
                .bg(GREEN)
                .add_modifier(Modifier::BOLD),
        ));
        if show_tag {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(tag.to_string(), Style::default().fg(DIM)));
        }
        spans.push(Span::raw(" ".repeat(right_start.saturating_sub(l_end))));

        // Build the right group at its real screen column so clicks land
        // on the chips. Paragraph clips anything past a narrow edge.
        let mut x = right_start;
        if show_host {
            spans.push(Span::styled(host.clone(), Style::default().fg(CYAN)));
            x += host_w;
            spans.push(Span::raw("  "));
            x += 2;
        }
        spans.push(chip_span(info_label, self.focus == Focus::Info, false));
        if x + info_w <= width {
            self.hits.push((
                Rect::new(area.x + x as u16, area.y, info_w as u16, 1),
                Hit::Info,
            ));
        }
        x += info_w;
        spans.push(Span::raw("  "));
        x += gap;
        spans.push(chip_span(help_label, self.focus == Focus::Help, false));
        if x + help_w <= width {
            self.hits.push((
                Rect::new(area.x + x as u16, area.y, help_w as u16, 1),
                Hit::Help,
            ));
        }
        if show_star {
            spans.push(Span::raw("  "));
            spans.push(Span::styled("★", Style::default().fg(GREEN)));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_status(&self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let (word, color) = self.status_word();
        let (connected, chat) = match &self.connected {
            Some(peer) => (true, peer.to_uppercase()),
            None => (false, "NEW CHAT".to_string()),
        };
        let mut left: Vec<Span<'static>> = vec![
            Span::raw(" "),
            Span::styled(
                "STATUS",
                Style::default().fg(DIM).add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                word.to_string(),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                if self.blink_on { "▌" } else { " " },
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
        ];
        if self.scroll > 0 {
            left.push(Span::raw("  "));
            left.push(Span::styled(
                format!("▲ SCROLLED UP {} · PGDN TO FOLLOW", self.scroll),
                Style::default().fg(AMBER),
            ));
        }
        let left_w: usize = left.iter().map(|span| span.content.width()).sum();
        let right_style = if connected {
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(FG)
        };
        let right = Span::styled(format!("{chat} "), right_style);
        let right_w = right.content.width();
        let pad = if width > left_w + right_w {
            width - left_w - right_w
        } else {
            1
        };
        left.push(Span::raw(" ".repeat(pad)));
        left.push(right);
        frame.render_widget(
            Paragraph::new(Line::from(left)).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_chat(&mut self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            self.chat_height = 0;
            return;
        }
        let width = usize::from(area.width);
        let height = usize::from(area.height).max(1);
        self.chat_height = height;

        let labels: Vec<String> = self.items.iter().map(item_label).collect();
        let label_cols = labels
            .iter()
            .map(|label| label.width())
            .max()
            .unwrap_or(3)
            .clamp(3, MAX_LABEL_COLS);
        let usable = width.saturating_sub(3);
        let body_x = 2 + label_cols + 2;
        let body_w = usable.saturating_sub(label_cols + 2).max(8);
        let mut lines: Vec<Line<'static>> = Vec::new();

        if self.items.is_empty() {
            let hint = match &self.connected {
                Some(peer) => format!("linked with {peer}. type a message and press Enter."),
                None => "waiting for the other device. start nullwave on both devices.".to_string(),
            };
            for (index, part) in wrap_text(&hint, usable.saturating_sub(4).max(8))
                .into_iter()
                .enumerate()
            {
                if index == 0 {
                    lines.push(Line::from(vec![
                        Span::raw("  "),
                        Span::styled(
                            "> ",
                            Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(part, Style::default().fg(DIM)),
                    ]));
                } else {
                    lines.push(Line::from(vec![
                        Span::raw("    "),
                        Span::styled(part, Style::default().fg(DIM)),
                    ]));
                }
            }
        }

        for (item, label) in self.items.iter_mut().zip(labels.iter()) {
            let label_style = kind_label_style(item.kind);
            let body_style = kind_body_style(item.kind);
            let pad = label_cols.saturating_sub(label.width());
            let prefix = |first: bool| -> Vec<Span<'static>> {
                if first {
                    vec![
                        Span::raw("  "),
                        Span::styled(label.clone(), label_style),
                        Span::raw(" ".repeat(pad + 2)),
                    ]
                } else {
                    vec![Span::raw(" ".repeat(body_x))]
                }
            };
            match &mut item.body {
                Body::Text(text) => {
                    for (index, part) in wrap_text(text, body_w).into_iter().enumerate() {
                        let mut spans = prefix(index == 0);
                        spans.push(Span::styled(part, body_style));
                        lines.push(Line::from(spans));
                    }
                }
                Body::Image {
                    jpeg,
                    width: img_w,
                    height: img_h,
                    art,
                } => {
                    let kb = jpeg.len() as f64 / 1024.0;
                    let caption = format!("[IMAGE {img_w}×{img_h} PX · {kb:.1} KB]");
                    for (index, part) in wrap_text(&caption, body_w).into_iter().enumerate() {
                        let mut spans = prefix(index == 0);
                        spans.push(Span::styled(part, Style::default().fg(AMBER)));
                        lines.push(Line::from(spans));
                    }
                    let max_cols = (body_w.min(MAX_ART_COLS as usize) as u16).max(8);
                    let need_art = match art {
                        Some(cache) => cache.cols != max_cols,
                        None => true,
                    };
                    if need_art {
                        match image::decode(jpeg) {
                            Ok(img) => {
                                let rendered = image::render_art(&img, max_cols, MAX_ART_ROWS);
                                *art = Some(ArtCache {
                                    cols: max_cols,
                                    lines: rendered,
                                });
                            }
                            Err(e) => {
                                lines.push(Line::from(vec![
                                    Span::raw(" ".repeat(body_x)),
                                    Span::styled(
                                        format!("cannot show image: {e}"),
                                        Style::default().fg(RED),
                                    ),
                                ]));
                            }
                        }
                    }
                    if let Some(cache) = art {
                        for art_line in &cache.lines {
                            let mut spans = Vec::with_capacity(art_line.spans.len() + 1);
                            spans.push(Span::raw(" ".repeat(body_x)));
                            spans.extend(art_line.spans.iter().cloned());
                            lines.push(Line::from(spans));
                        }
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

        if max_scroll > 0 && area.width > 0 {
            let track_x = area.x + area.width - 1;
            let total = total.max(1);
            let thumb = ((height * height) / total).clamp(1, height);
            let span = height.saturating_sub(thumb);
            let thumb_start = if max_scroll == 0 || span == 0 {
                0
            } else {
                (start * span) / max_scroll
            };
            let rows: Vec<Line<'static>> = (0..height)
                .map(|row| {
                    let in_thumb = row >= thumb_start && row < thumb_start + thumb;
                    let (symbol, style) = if in_thumb {
                        ("█", Style::default().fg(GREEN))
                    } else {
                        ("│", Style::default().fg(LINE))
                    };
                    Line::from(Span::styled(symbol, style))
                })
                .collect();
            frame.render_widget(
                Paragraph::new(rows).style(Style::default().bg(BG)),
                Rect::new(track_x, area.y, 1, area.height),
            );
        }
    }

    fn draw_input_label(&self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let line = Line::from(vec![
            Span::raw("  "),
            Span::styled(
                "MSG",
                Style::default().fg(DIM).add_modifier(Modifier::BOLD),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_entry(&mut self, frame: &mut Frame, area: Rect) {
        let box_width = area.width.saturating_sub(2);
        if area.width < 8 || area.height < 3 || box_width < 6 {
            return;
        }
        let box_rect = Rect::new(area.x + 1, area.y, box_width, 3);
        let focused = self.focus == Focus::Input && self.panel.is_none();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(if focused { GREEN } else { LINE }))
            .style(Style::default().bg(BG).fg(FG));
        frame.render_widget(block, box_rect);
        self.hits.push((box_rect, Hit::Input));

        let inner_x = box_rect.x + 1;
        let inner_y = box_rect.y + 1;
        let inner_w = usize::from(box_rect.width.saturating_sub(2));
        if inner_w < 8 {
            return;
        }
        let send_w = 8usize;
        let show_send = inner_w >= 21;
        let chip_rel_x = inner_w.saturating_sub(1 + send_w);
        let text_w = if show_send {
            chip_rel_x.saturating_sub(4)
        } else {
            inner_w.saturating_sub(4)
        }
        .max(1);
        let empty = self.input.is_empty();
        let (shown, cursor_col) = if empty {
            (
                truncate_to_width("type a message, press enter", text_w),
                0usize,
            )
        } else {
            slice_input(&self.input.text, self.input.cursor, text_w)
        };
        let shown_width = shown.width();
        let mut spans: Vec<Span<'static>> = vec![
            Span::raw(" "),
            Span::styled(
                ">",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            if empty {
                Span::styled(shown, Style::default().fg(DIM))
            } else {
                Span::styled(shown, Style::default().fg(BRIGHT))
            },
        ];
        if show_send {
            let used = 3 + shown_width;
            let pad = chip_rel_x.saturating_sub(used);
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(chip_span(
                "[ SEND ]",
                self.focus == Focus::Send && self.panel.is_none(),
                true,
            ));
            let send_abs_x = inner_x + chip_rel_x as u16;
            self.hits.push((
                Rect::new(send_abs_x, inner_y, send_w as u16, 1),
                Hit::Send,
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
            Rect::new(inner_x, inner_y, inner_w as u16, 1),
        );
        if focused {
            let x = inner_x + 3 + cursor_col as u16;
            let max_x = inner_x + inner_w.saturating_sub(2) as u16;
            frame.set_cursor_position((x.min(max_x), inner_y));
        }
    }

    fn draw_actions(&mut self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let mut spans: Vec<Span<'static>> = vec![Span::raw("  ")];
        let mut x = 2usize;
        let chips = [
            ("[ IMG ]", Hit::Image, Focus::Image, false),
            ("[ CLEAR ]", Hit::Clear, Focus::Clear, false),
        ];
        for (label, hit, focus, primary) in chips {
            let w = label.width();
            if x + w <= width {
                spans.push(chip_span(label, self.focus == focus, primary));
                self.hits.push((
                    Rect::new(area.x + x as u16, area.y, w as u16, 1),
                    hit,
                ));
            }
            x += w + 2;
            spans.push(Span::raw("  "));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_note(&self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let note = "no server . no account . chats are not saved";
        let hint = "TAB buttons · CTRL+C quit";
        let left_w = 1 + note.width();
        let right_w = hint.width() + 1;
        let mut spans: Vec<Span<'static>> = vec![
            Span::raw(" "),
            Span::styled(note, Style::default().fg(DIM)),
        ];
        if left_w + 2 + right_w <= width {
            spans.push(Span::raw(" ".repeat(width - left_w - right_w)));
            spans.push(Span::styled(hint.to_string(), Style::default().fg(DIM)));
            spans.push(Span::raw(" "));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
            area,
        );
    }

    fn draw_panel(&mut self, frame: &mut Frame, area: Rect) {
        let view = match self.panel.as_ref() {
            Some(Panel::Help) => PanelView::Help,
            Some(Panel::Info) => PanelView::Info,
            Some(Panel::Clear { focus }) => PanelView::Clear(*focus),
            Some(Panel::Image(img)) => PanelView::Image(ImageSnapshot {
                path: img.path.clone(),
                error: img.error.clone(),
                focus: img.focus,
            }),
            None => return,
        };
        match view {
            PanelView::Help => draw_help_panel(
                frame,
                area,
                &mut self.panel_scroll,
                &mut self.panel_max_scroll,
                &mut self.hits,
            ),
            PanelView::Info => {
                let data = self.info_data();
                draw_info_panel(
                    frame,
                    area,
                    &data,
                    &mut self.panel_scroll,
                    &mut self.panel_max_scroll,
                    &mut self.hits,
                );
            }
            PanelView::Clear(focus) => draw_clear_panel(frame, area, focus, &mut self.hits),
            PanelView::Image(snapshot) => draw_image_panel(frame, area, &snapshot, &mut self.hits),
        }
    }
}

/// Run the app event loop until the user quits.
pub fn run(terminal: &mut DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    loop {
        app.drain_events();
        app.tick();
        terminal.draw(|frame| app.draw(frame))?;
        if app.should_quit() {
            return Ok(());
        }
        if event::poll(Duration::from_millis(40))? {
            match event::read()? {
                Event::Key(key) => app.on_key(key),
                Event::Mouse(mouse) => app.on_mouse(mouse),
                Event::Paste(text) => app.on_paste(text),
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
}

fn rect_has(rect: Rect, column: u16, row: u16) -> bool {
    column >= rect.x
        && column < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

fn chip_span(text: &str, focused: bool, primary: bool) -> Span<'static> {
    let style = if focused {
        Style::default()
            .fg(BG)
            .bg(GREEN)
            .add_modifier(Modifier::BOLD)
    } else if primary {
        Style::default().fg(GREEN).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(FG)
    };
    Span::styled(text.to_string(), style)
}

fn draw_rule(frame: &mut Frame, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let line = Line::from(Span::styled(
        "─".repeat(usize::from(area.width)),
        Style::default().fg(LINE),
    ));
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(BG)),
        area,
    );
}

fn item_label(item: &ChatItem) -> String {
    match item.kind {
        Kind::Mine => "YOU".to_string(),
        Kind::System => "SYS".to_string(),
        Kind::Error => "ERROR".to_string(),
        Kind::Peer => fit_label(&item.from.to_uppercase(), MAX_LABEL_COLS),
    }
}

fn kind_label_style(kind: Kind) -> Style {
    match kind {
        Kind::Mine => Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
        Kind::Peer => Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        Kind::System => Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        Kind::Error => Style::default().fg(RED).add_modifier(Modifier::BOLD),
    }
}

fn kind_body_style(kind: Kind) -> Style {
    match kind {
        Kind::Mine => Style::default().fg(BRIGHT),
        Kind::Peer => Style::default().fg(FG),
        Kind::System => Style::default().fg(FG),
        Kind::Error => Style::default().fg(RED),
    }
}

fn fit_label(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = char_width(ch);
        if used + w > max.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

fn char_width(c: char) -> usize {
    UnicodeWidthChar::width(c).unwrap_or(0)
}

fn truncate_to_width(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = char_width(ch);
        if used + w > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

/// Cut a single-line text field to `width` cells around the cursor.
/// Returns the visible text and the cursor column inside it.
fn slice_input(text: &str, cursor: usize, width: usize) -> (String, usize) {
    if width == 0 {
        return (String::new(), 0);
    }
    let cursor = cursor.min(text.len());
    let max_before = width.saturating_sub(1);
    let before: Vec<char> = text[..cursor].chars().collect();
    let mut used = 0usize;
    let mut start = before.len();
    while start > 0 {
        let w = char_width(before[start - 1]);
        if used + w > max_before {
            break;
        }
        used += w;
        start -= 1;
    }
    let mut out: String = before[start..].iter().collect();
    let cursor_col = used;
    let mut remaining = width - used;
    for ch in text[cursor..].chars() {
        let w = char_width(ch);
        if w == 0 {
            out.push(ch);
            continue;
        }
        if w > remaining {
            break;
        }
        out.push(ch);
        remaining -= w;
    }
    (out, cursor_col)
}

fn prev_boundary(text: &str, index: usize) -> usize {
    text[..index.min(text.len())]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn next_boundary(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    text[index..]
        .char_indices()
        .nth(1)
        .map(|(i, _)| index + i)
        .unwrap_or(text.len())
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

/// Turn an image path into a file system path. Handles quotes, `~`, and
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

fn panel_width(area: Rect, pref: u16) -> u16 {
    let max_w = if area.width > 4 {
        area.width - 4
    } else {
        area.width
    };
    pref.min(max_w).max(1)
}

fn panel_height(area: Rect, content_rows: usize) -> u16 {
    let max_h = if area.height > 2 {
        area.height - 2
    } else {
        area.height
    };
    let wanted = (content_rows as u16).saturating_add(6);
    wanted.min(max_h).max(1)
}

/// Draw the panel box, title bar and close chip. Returns the inner area.
fn panel_frame(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    width: u16,
    height: u16,
    hits: &mut Vec<(Rect, Hit)>,
) -> Option<Rect> {
    if width < 12 || height < 7 {
        return None;
    }
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    let rect = Rect::new(x, y, width, height);
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(GREEN))
        .style(Style::default().bg(PANEL_BG).fg(FG));
    frame.render_widget(block, rect);
    let inner = Rect::new(
        rect.x + 1,
        rect.y + 1,
        rect.width.saturating_sub(2),
        rect.height.saturating_sub(2),
    );
    if inner.width == 0 || inner.height == 0 {
        return None;
    }
    let title_line = Line::from(Span::styled(
        format!(" {title}"),
        Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(
        Paragraph::new(title_line).style(Style::default().bg(PANEL_BG)),
        Rect::new(
            inner.x,
            inner.y,
            inner.width.saturating_sub(7),
            1,
        ),
    );
    let close = "[ X ]";
    let close_w = close.width() as u16;
    if inner.width >= close_w + 2 {
        let close_x = inner.x + inner.width - close_w - 1;
        frame.render_widget(
            Paragraph::new(Line::from(chip_span(close, false, false)))
                .style(Style::default().bg(PANEL_BG)),
            Rect::new(close_x, inner.y, close_w, 1),
        );
        hits.push((Rect::new(close_x, inner.y, close_w, 1), Hit::ClosePanel));
    }
    if inner.height >= 2 {
        let rule = Line::from(Span::styled(
            "─".repeat(usize::from(inner.width)),
            Style::default().fg(LINE),
        ));
        frame.render_widget(
            Paragraph::new(rule).style(Style::default().bg(PANEL_BG)),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
    }
    Some(inner)
}

fn draw_centered_lines(frame: &mut Frame, inner: Rect, lines: Vec<Line<'static>>) {
    if inner.height < 4 {
        return;
    }
    let content = Rect::new(
        inner.x,
        inner.y + 3,
        inner.width,
        inner.height.saturating_sub(3),
    );
    frame.render_widget(
        Paragraph::new(Text::from(lines)).style(Style::default().bg(PANEL_BG)),
        content,
    );
}

fn push_labeled(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    desc: &str,
    wrap_w: usize,
) {
    let prefix_w = 3 + 12 + 1;
    let desc_w = wrap_w.saturating_sub(prefix_w).max(8);
    for (index, part) in wrap_text(desc, desc_w).into_iter().enumerate() {
        if index == 0 {
            lines.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(
                    format!("{label:<12}"),
                    Style::default().fg(BRIGHT).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(part, Style::default().fg(FG)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(prefix_w)),
                Span::styled(part, Style::default().fg(FG)),
            ]));
        }
    }
}

fn push_note(lines: &mut Vec<Line<'static>>, text: &str, wrap_w: usize) {
    for part in wrap_text(text, wrap_w.saturating_sub(3).max(8)) {
        lines.push(Line::from(vec![
            Span::raw("   "),
            Span::styled(part, Style::default().fg(DIM)),
        ]));
    }
}

fn push_field(lines: &mut Vec<Line<'static>>, label: &str, value: &str, wrap_w: usize) {
    let prefix_w = 1 + 14 + 1;
    let value_w = wrap_w.saturating_sub(prefix_w).max(8);
    for (index, part) in wrap_text(value, value_w).into_iter().enumerate() {
        if index == 0 {
            lines.push(Line::from(vec![
                Span::raw(" "),
                Span::styled(
                    format!("{label:<14}"),
                    Style::default().fg(DIM).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(part, Style::default().fg(BRIGHT)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(prefix_w)),
                Span::styled(part, Style::default().fg(BRIGHT)),
            ]));
        }
    }
}

fn help_lines(inner_w: usize) -> Vec<Line<'static>> {
    let wrap_w = inner_w.saturating_sub(2).max(8);
    let heading = |text: &str| {
        Line::from(Span::styled(
            format!(" {text}"),
            Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
        ))
    };
    let mut lines = Vec::new();
    lines.push(heading("CONTROLS"));
    push_labeled(
        &mut lines,
        "Enter",
        "send the message",
        wrap_w,
    );
    push_labeled(
        &mut lines,
        "Tab",
        "move between the input and the buttons",
        wrap_w,
    );
    push_labeled(
        &mut lines,
        "Esc",
        "close a panel, or clear the message box",
        wrap_w,
    );
    push_labeled(
        &mut lines,
        "PgUp / PgDn",
        "scroll the chat, or an open help/info panel",
        wrap_w,
    );
    push_labeled(&mut lines, "Ctrl+C", "quit Nullwave", wrap_w);
    lines.push(heading("BUTTONS"));
    push_labeled(&mut lines, "[ IMG ]", "send a PNG or JPEG picture", wrap_w);
    push_labeled(
        &mut lines,
        "[ CLEAR ]",
        "clear this chat on this device",
        wrap_w,
    );
    push_labeled(&mut lines, "[ INFO ]", "device and link details", wrap_w);
    push_labeled(&mut lines, "[ HELP ]", "this panel", wrap_w);
    lines.push(heading("NOTES"));
    push_note(
        &mut lines,
        "Run it on both devices. They find each other by themselves.",
        wrap_w,
    );
    push_note(
        &mut lines,
        "Your name is your device login user. There are no accounts.",
        wrap_w,
    );
    push_note(
        &mut lines,
        "Chats stay in memory only and vanish when Nullwave closes.",
        wrap_w,
    );
    push_note(
        &mut lines,
        "Mouse clicks work on every button.",
        wrap_w,
    );
    lines
}

fn draw_help_panel(
    frame: &mut Frame,
    area: Rect,
    scroll: &mut usize,
    max_scroll_out: &mut usize,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let width = panel_width(area, HELP_PREF_WIDTH);
    let inner_w = usize::from(width.saturating_sub(2));
    let lines = help_lines(inner_w);
    draw_scrollable_panel(
        frame,
        area,
        "HELP",
        width,
        lines,
        scroll,
        max_scroll_out,
        hits,
    );
}

fn draw_info_panel(
    frame: &mut Frame,
    area: Rect,
    data: &InfoData,
    scroll: &mut usize,
    max_scroll_out: &mut usize,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let width = panel_width(area, INFO_PREF_WIDTH);
    let inner_w = usize::from(width.saturating_sub(2));
    let wrap_w = inner_w.saturating_sub(2).max(8);
    let mut lines = Vec::new();
    push_field(&mut lines, "DEVICE", &data.device, wrap_w);
    push_field(&mut lines, "NODE ID", &data.node_id, wrap_w);
    push_field(&mut lines, "ADVERTISEMENT", &data.adv_name, wrap_w);
    push_field(&mut lines, "LINK", &data.link, wrap_w);
    push_field(&mut lines, "RADIO", &data.radio, wrap_w);
    push_field(&mut lines, "MESSAGES", &data.messages, wrap_w);
    push_field(&mut lines, "IMAGES", &data.images, wrap_w);
    push_field(
        &mut lines,
        "VERSION",
        concat!("v", env!("CARGO_PKG_VERSION")),
        wrap_w,
    );
    lines.push(Line::raw(""));
    push_note(
        &mut lines,
        "Chats stay in memory only and vanish when Nullwave closes.",
        wrap_w,
    );
    draw_scrollable_panel(
        frame,
        area,
        "INFO",
        width,
        lines,
        scroll,
        max_scroll_out,
        hits,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_scrollable_panel(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    width: u16,
    lines: Vec<Line<'static>>,
    scroll: &mut usize,
    max_scroll_out: &mut usize,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let height = panel_height(area, lines.len());
    let Some(inner) = panel_frame(frame, area, title, width, height, hits) else {
        *scroll = 0;
        *max_scroll_out = 0;
        return;
    };
    let content_rows = usize::from(inner.height.saturating_sub(3)).max(1);
    let max_scroll = lines.len().saturating_sub(content_rows);
    *max_scroll_out = max_scroll;
    let scroll_now = (*scroll).min(max_scroll);
    *scroll = scroll_now;
    if max_scroll > 0 {
        let hint = format!("↑↓ scroll {}/{}", scroll_now + 1, max_scroll + 1);
        let hint_w = hint.width() as u16;
        let close_w = "[ X ]".width() as u16;
        if inner.width >= close_w + 3 + hint_w + 8 {
            let close_x = inner.x + inner.width - close_w - 1;
            let hint_x = close_x.saturating_sub(2 + hint_w);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(DIM))))
                    .style(Style::default().bg(PANEL_BG)),
                Rect::new(hint_x, inner.y, hint_w, 1),
            );
        }
    }
    let content = Rect::new(
        inner.x,
        inner.y + 3,
        inner.width,
        inner.height.saturating_sub(3),
    );
    let visible: Vec<Line<'static>> = lines
        .into_iter()
        .skip(scroll_now)
        .take(content_rows)
        .collect();
    frame.render_widget(
        Paragraph::new(Text::from(visible)).style(Style::default().bg(PANEL_BG)),
        content,
    );
}

fn draw_clear_panel(
    frame: &mut Frame,
    area: Rect,
    focus: ClearFocus,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let width = panel_width(area, CLEAR_PREF_WIDTH);
    let inner_w = usize::from(width.saturating_sub(2));
    let wrap_w = inner_w.saturating_sub(2).max(8);
    let body_w = wrap_w.saturating_sub(1).max(8);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for part in wrap_text("clear this chat on this screen? this cannot be undone.", body_w) {
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(part, Style::default().fg(BRIGHT)),
        ]));
    }
    for part in wrap_text("the other device keeps its own copy of this chat.", body_w) {
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(part, Style::default().fg(DIM)),
        ]));
    }
    lines.push(Line::raw(""));
    let button_row = lines.len();
    lines.push(Line::from(vec![
        Span::raw("  "),
        chip_span("[ CANCEL ]", focus == ClearFocus::Cancel, false),
        Span::raw("  "),
        chip_span("[ CLEAR ]", focus == ClearFocus::Clear, false),
    ]));
    let height = panel_height(area, lines.len());
    let Some(inner) = panel_frame(frame, area, "CLEAR CHAT", width, height, hits) else {
        return;
    };
    let content_y = inner.y + 3;
    if inner.width >= 25 && content_y + button_row as u16 + 1 < inner.y + inner.height {
        hits.push((
            Rect::new(inner.x + 2, content_y + button_row as u16, 10, 1),
            Hit::ClearCancel,
        ));
        hits.push((
            Rect::new(inner.x + 14, content_y + button_row as u16, 9, 1),
            Hit::ClearConfirm,
        ));
    }
    draw_centered_lines(frame, inner, lines);
}

fn draw_image_panel(
    frame: &mut Frame,
    area: Rect,
    snap: &ImageSnapshot,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let width = panel_width(area, IMAGE_PREF_WIDTH);
    let inner_w = usize::from(width.saturating_sub(2));
    let wrap_w = inner_w.saturating_sub(2).max(8);
    let error_lines = match &snap.error {
        Some(err) => wrap_text(err, wrap_w.saturating_sub(2).max(8)),
        None => Vec::new(),
    };
    let note_lines: Vec<String> = {
        let note_w = wrap_w.saturating_sub(2).max(8);
        let mut parts = Vec::new();
        parts.extend(wrap_text(
            "drag a file here or type its path. PNG or JPEG only.",
            note_w,
        ));
        parts.extend(wrap_text(
            "it is shrunk to 112 px and re-encoded small before sending.",
            note_w,
        ));
        parts
    };
    let error_rows = error_lines.len();
    let rows = 7 + error_rows + note_lines.len();
    let height = panel_height(area, rows);
    let Some(inner) = panel_frame(frame, area, "SEND IMAGE", width, height, hits) else {
        return;
    };
    let content_y = inner.y + 3;
    let content_w = inner.width;
    if content_w == 0 {
        return;
    }

    // FILE PATH label
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " FILE PATH",
            Style::default().fg(DIM).add_modifier(Modifier::BOLD),
        )))
        .style(Style::default().bg(PANEL_BG)),
        Rect::new(inner.x, content_y, content_w, 1),
    );

    // Path entry box
    let box_y = content_y + 1;
    if content_w >= 12 && box_y + 3 < inner.y + inner.height {
        let box_rect = Rect::new(inner.x + 1, box_y, content_w.saturating_sub(2), 3);
        let focused = snap.focus == ImageFocus::Path;
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(if focused { GREEN } else { LINE }))
            .style(Style::default().bg(PANEL_BG).fg(FG));
        frame.render_widget(block, box_rect);
        hits.push((box_rect, Hit::ImagePath));
        let text_w = usize::from(box_rect.width.saturating_sub(5)).max(1);
        let empty = snap.path.is_empty();
        let (shown, cursor_col) = if empty {
            (
                truncate_to_width("type or paste a PNG or JPEG path", text_w),
                0usize,
            )
        } else {
            slice_input(&snap.path.text, snap.path.cursor, text_w)
        };
        let spans: Vec<Span<'static>> = vec![
            Span::raw(" "),
            Span::styled(
                ">",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            if empty {
                Span::styled(shown, Style::default().fg(DIM))
            } else {
                Span::styled(shown, Style::default().fg(BRIGHT))
            },
        ];
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(PANEL_BG)),
            Rect::new(box_rect.x + 1, box_y + 1, box_rect.width.saturating_sub(2), 1),
        );
        if focused {
            let x = box_rect.x + 4 + cursor_col as u16;
            let max_x = box_rect.x + box_rect.width.saturating_sub(2);
            frame.set_cursor_position((x.min(max_x), box_y + 1));
        }
    }

    // Error text
    let mut y = box_y + 3;
    for line in &error_lines {
        if y >= inner.y + inner.height {
            break;
        }
        let spans = vec![
            Span::raw("  "),
            Span::styled(line.clone(), Style::default().fg(RED)),
        ];
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(PANEL_BG)),
            Rect::new(inner.x, y, content_w, 1),
        );
        y += 1;
    }

    // Buttons
    let buttons_y = y + 1;
    if inner.width >= 30 && buttons_y < inner.y + inner.height {
        let spans = vec![
            Span::raw("  "),
            chip_span("[ SEND ]", snap.focus == ImageFocus::Send, true),
            Span::raw("  "),
            chip_span("[ CANCEL ]", snap.focus == ImageFocus::Cancel, false),
        ];
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(PANEL_BG)),
            Rect::new(inner.x, buttons_y, content_w, 1),
        );
        hits.push((
            Rect::new(inner.x + 2, buttons_y, 8, 1),
            Hit::ImageSend,
        ));
        hits.push((
            Rect::new(inner.x + 12, buttons_y, 10, 1),
            Hit::ImageCancel,
        ));
    }

    // Notes
    let notes_y = buttons_y + 2;
    for (index, line) in note_lines.iter().enumerate() {
        let row = notes_y + index as u16;
        if row >= inner.y + inner.height {
            break;
        }
        let spans = vec![
            Span::raw("  "),
            Span::styled(line.clone(), Style::default().fg(DIM)),
        ];
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(PANEL_BG)),
            Rect::new(inner.x, row, content_w, 1),
        );
    }
}

/// Width in terminal cells of a string, clamped to a `usize` count.
#[cfg(test)]
fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::path::PathBuf;

    fn test_app() -> (App, mpsc::UnboundedReceiver<Outgoing>) {
        let (app, ev_tx, out_rx) = test_app_with_events();
        drop(ev_tx);
        (app, out_rx)
    }

    fn test_app_with_events(
    ) -> (
        App,
        mpsc::UnboundedSender<LinkEvent>,
        mpsc::UnboundedReceiver<Outgoing>,
    ) {
        let identity = Identity {
            username: "tester".into(),
            id: 0x1234_5678_9abc_def0,
        };
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        (App::new(identity, out_tx, ev_rx), ev_tx, out_rx)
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

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
    }

    fn find_text(screen: &str, needle: &str) -> (u16, u16) {
        for (row, line) in screen.lines().enumerate() {
            if let Some(byte) = line.find(needle) {
                let column = line[..byte].chars().count();
                return (column as u16, row as u16);
            }
        }
        panic!("{needle:?} not found on screen:\n{screen}");
    }

    fn click(app: &mut App, column: u16, row: u16) {
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    }

    fn make_test_png(width: u32, height: u32) -> PathBuf {
        let img = ::image::RgbImage::from_fn(width, height, |x, y| {
            ::image::Rgb([(x * 2) as u8, (y * 3) as u8, 120])
        });
        let path = std::env::temp_dir().join(format!(
            "nullwave-ui-test-{}-{}-{}.png",
            std::process::id(),
            width,
            height
        ));
        img.save(&path).unwrap();
        path
    }

    fn jpeg_for_test() -> Vec<u8> {
        let img = ::image::DynamicImage::ImageRgb8(::image::RgbImage::from_fn(
            40,
            30,
            |x, y| ::image::Rgb([(x * 6) as u8, (y * 8) as u8, 120]),
        ));
        let mut jpeg = Vec::new();
        let mut encoder = ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 60);
        encoder.encode_image(&img).unwrap();
        jpeg
    }

    #[test]
    fn welcome_screen_has_the_app_layout() {
        let (mut app, _rx) = test_app();
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("NULLWAVE"));
        assert!(screen.contains("P2P MESSENGER"));
        assert!(screen.contains("nw-123456789abcdef0 :: SCANNING"));
        assert!(screen.contains("[ INFO ]"));
        assert!(screen.contains("[ HELP ]"));
        assert!(screen.contains("STATUS"));
        assert!(screen.contains("SEARCHING"));
        assert!(screen.contains("▌"));
        assert!(screen.contains("NEW CHAT"));
        assert!(screen.contains("waiting for the other device"));
        assert!(screen.contains("MSG"));
        assert!(screen.contains("type a message, press enter"));
        assert!(screen.contains("[ SEND ]"));
        assert!(screen.contains("[ IMG ]"));
        assert!(screen.contains("[ CLEAR ]"));
        assert!(!screen.contains("tester@nullwave"));
    }

    #[test]
    fn smaller_terminals_still_show_the_main_controls() {
        let (mut app, _rx) = test_app();
        let screen = render(&mut app, 64, 20);
        assert!(screen.contains("NULLWAVE"));
        assert!(screen.contains("[ INFO ]"));
        assert!(screen.contains("[ HELP ]"));
        assert!(screen.contains("[ SEND ]"));
        assert!(screen.contains("[ IMG ]"));
        assert!(screen.contains("[ CLEAR ]"));
        assert!(screen.contains("waiting for the other device"));
    }

    #[test]
    fn typing_without_a_peer_keeps_the_draft_and_shows_an_error() {
        let (mut app, _rx) = test_app();
        type_text(&mut app, "hello");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.input.text, "hello");
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("ERROR"));
        assert!(screen.contains("not linked"));
        assert!(screen.contains("hello"));
    }

    #[test]
    fn paste_keeps_text_on_one_line() {
        let (mut app, _rx) = test_app();
        app.on_paste("hello\nworld\r\nagain".into());
        assert_eq!(app.input.text, "hello world  again");
    }

    #[test]
    fn renders_text_and_image_messages() {
        let (mut app, _rx) = test_app();
        app.connected = Some("bob".into());
        app.push_mine_text("hi bob, look at this".into());
        app.push_peer_text("bob".into(), "hey tester".into());
        app.items.push(ChatItem::image(
            Kind::Peer,
            "bob",
            jpeg_for_test(),
            40,
            30,
        ));
        let screen = render(&mut app, 100, 46);
        assert!(screen.contains("YOU"));
        assert!(screen.contains("hi bob, look at this"));
        assert!(screen.contains("BOB"));
        assert!(screen.contains("hey tester"));
        assert!(screen.contains("[IMAGE 40×30 PX"));
        assert!(screen.contains("▀"), "the image should be drawn with half blocks");
        assert!(screen.contains("READY"));
        assert!(screen.contains(":: LINKED"));
    }

    #[test]
    fn tab_cycles_through_the_buttons_and_help_opens_and_closes() {
        let (mut app, _rx) = test_app();
        assert_eq!(app.focus, Focus::Input);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Send);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Image);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Clear);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Info);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Help);
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.panel, Some(Panel::Help)));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("CONTROLS"));
        assert!(screen.contains("BUTTONS"));
        assert!(screen.contains("NOTES"));
        assert!(screen.contains("[ X ]"));
        assert!(screen.contains("Mouse clicks work"));
        press(&mut app, KeyCode::Esc);
        assert!(app.panel.is_none());
        let screen = render(&mut app, 100, 30);
        assert!(!screen.contains("CONTROLS"));
        assert!(screen.contains("waiting for the other device"));
        app.on_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(app.focus, Focus::Help);
    }

    #[test]
    fn info_panel_lists_device_and_link() {
        let (mut app, _rx) = test_app();
        app.connected = Some("bob".into());
        app.push_mine_text("one".into());
        app.push_peer_text("bob".into(), "two".into());
        app.items.push(ChatItem::image(
            Kind::Mine,
            "tester",
            jpeg_for_test(),
            40,
            30,
        ));
        for _ in 0..4 {
            press(&mut app, KeyCode::Tab);
        }
        assert_eq!(app.focus, Focus::Info);
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.panel, Some(Panel::Info)));
        let screen = render(&mut app, 100, 34);
        assert!(screen.contains("DEVICE"));
        assert!(screen.contains("tester"));
        assert!(screen.contains("NODE ID"));
        assert!(screen.contains("123456789abcdef0"));
        assert!(screen.contains("ADVERTISEMENT"));
        assert!(screen.contains("nw-123456789abcdef0"));
        assert!(screen.contains("LINKED TO BOB"));
        assert!(screen.contains("RADIO"));
        assert!(screen.contains("MESSAGES"));
        assert!(screen.contains("1 SENT · 1 RECEIVED"));
        assert!(screen.contains("IMAGES"));
        assert!(screen.contains("1 SENT · 0 RECEIVED"));
        press(&mut app, KeyCode::Esc);
        assert!(app.panel.is_none());
    }

    #[test]
    fn image_panel_sends_a_picture_through_the_paste_field() {
        let (mut app, mut out_rx) = test_app();
        app.connected = Some("bob".into());
        let path = make_test_png(120, 80);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Image);
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.panel, Some(Panel::Image(_))));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("SEND IMAGE"));
        assert!(screen.contains("FILE PATH"));
        assert!(screen.contains("type or paste a PNG or JPEG path"));
        assert!(screen.contains("[ SEND ]"));
        assert!(screen.contains("[ CANCEL ]"));
        assert!(screen.contains("[ X ]"));
        app.on_paste(format!("\"{}\"", path.display()));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("nullwave-ui-test"));
        press(&mut app, KeyCode::Enter);
        let _ = std::fs::remove_file(&path);
        assert!(app.panel.is_none());
        let screen = render(&mut app, 100, 34);
        assert!(screen.contains("YOU"));
        assert!(screen.contains("[IMAGE"));
        assert!(screen.contains("▀"));
        assert!(matches!(
            out_rx.try_recv(),
            Ok(Outgoing::Image(jpeg)) if !jpeg.is_empty()
        ));
    }

    #[test]
    fn image_panel_shows_an_error_and_stays_open() {
        let (mut app, _rx) = test_app();
        app.connected = Some("bob".into());
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Enter);
        app.on_paste("/definitely/not/here.png".into());
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.panel, Some(Panel::Image(_))));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("cannot open"));
        assert!(screen.contains("SEND IMAGE"));
        press(&mut app, KeyCode::Esc);
        assert!(app.panel.is_none());
        assert!(app.items.is_empty());
    }

    #[test]
    fn image_panel_needs_a_peer_before_sending() {
        let (mut app, mut out_rx) = test_app();
        let path = make_test_png(24, 16);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Enter);
        app.on_paste(path.display().to_string());
        press(&mut app, KeyCode::Enter);
        let _ = std::fs::remove_file(&path);
        assert!(matches!(app.panel, Some(Panel::Image(_))));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("not linked"));
        assert!(out_rx.try_recv().is_err());
        press(&mut app, KeyCode::Esc);
        assert!(app.panel.is_none());
    }

    #[test]
    fn clear_chat_asks_first_and_clears_on_confirm() {
        let (mut app, _rx) = test_app();
        app.connected = Some("bob".into());
        app.push_mine_text("keep me".into());
        for _ in 0..3 {
            press(&mut app, KeyCode::Tab);
        }
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.panel, Some(Panel::Clear { .. })));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("CLEAR CHAT"));
        assert!(screen.contains("cannot be undone"));
        assert!(screen.contains("[ CANCEL ]"));
        assert!(screen.contains("[ CLEAR ]"));
        // Cancel is focused first: Enter keeps the chat.
        press(&mut app, KeyCode::Enter);
        assert!(app.panel.is_none());
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("keep me"));
        // Open again, move to CLEAR, and confirm.
        for _ in 0..3 {
            press(&mut app, KeyCode::Tab);
        }
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Enter);
        assert!(app.panel.is_none());
        assert!(app.items.is_empty());
        let screen = render(&mut app, 100, 30);
        assert!(!screen.contains("keep me"));
        assert!(screen.contains("linked with bob"));
    }

    #[test]
    fn mouse_clicks_open_panels_send_and_close() {
        let (mut app, mut out_rx) = test_app();
        app.connected = Some("bob".into());
        let screen = render(&mut app, 100, 30);
        let (col, row) = find_text(&screen, "[ HELP ]");
        click(&mut app, col, row);
        assert!(matches!(app.panel, Some(Panel::Help)));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("CONTROLS"));
        let (col, row) = find_text(&screen, "[ X ]");
        click(&mut app, col, row);
        assert!(app.panel.is_none());

        let screen = render(&mut app, 100, 30);
        let (col, row) = find_text(&screen, "[ IMG ]");
        click(&mut app, col, row);
        assert!(matches!(app.panel, Some(Panel::Image(_))));
        press(&mut app, KeyCode::Esc);

        type_text(&mut app, "click send");
        let screen = render(&mut app, 100, 30);
        let (col, row) = find_text(&screen, "[ SEND ]");
        click(&mut app, col, row);
        assert_eq!(app.input.text, "");
        assert!(matches!(out_rx.try_recv(), Ok(Outgoing::Text(text)) if text == "click send"));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("click send"));
        assert!(screen.contains("YOU"));
    }

    #[test]
    fn scrolling_up_stays_put_when_a_new_message_arrives() {
        let (mut app, _rx) = test_app();
        app.connected = Some("bob".into());
        for index in 0..30 {
            app.push_peer_text("bob".into(), format!("line {index}"));
        }
        let _ = render(&mut app, 80, 20);
        press(&mut app, KeyCode::PageUp);
        let before = render(&mut app, 80, 20);
        assert!(before.contains("SCROLLED UP"));
        assert!(before.contains("PGDN TO FOLLOW"));
        assert!(!before.contains("line 29"));
        app.push_peer_text("bob".into(), "a new line".into());
        let after = render(&mut app, 80, 20);
        let chat_before: Vec<&str> = before.lines().skip(3).take(10).collect();
        let chat_after: Vec<&str> = after.lines().skip(3).take(10).collect();
        assert_eq!(chat_before, chat_after, "the scrolled chat should not move");
        assert!(!after.contains("a new line"));
    }

    #[test]
    fn small_terminals_keep_the_message_box_visible() {
        let (mut app, _rx) = test_app();
        let screen = render(&mut app, 40, 12);
        assert!(screen.contains("NULLWAVE"));
        assert!(screen.contains("STATUS"));
        assert!(screen.contains("waiting for the other device"));
        assert!(screen.contains("type a message"));
        assert!(screen.contains("[ SEND ]"));
        type_text(&mut app, "hi");
        let screen = render(&mut app, 40, 12);
        assert!(screen.contains("hi"));
        press(&mut app, KeyCode::Esc);
        let screen = render(&mut app, 50, 14);
        assert!(screen.contains("type a message, press enter"));
        assert!(screen.contains("[ SEND ]"));
        assert!(screen.contains("[ IMG ]"));
        assert!(screen.contains("[ CLEAR ]"));
    }

    #[test]
    fn help_panel_scrolls_on_short_terminals() {
        let (mut app, _rx) = test_app();
        app.open_panel(Panel::Help);
        let screen = render(&mut app, 56, 14);
        assert!(screen.contains("CONTROLS"));
        assert!(screen.contains("scroll"));
        assert!(!screen.contains("NOTES"));
        press(&mut app, KeyCode::PageDown);
        press(&mut app, KeyCode::PageDown);
        let screen = render(&mut app, 56, 14);
        assert!(screen.contains("NOTES"));
        press(&mut app, KeyCode::End);
        let screen = render(&mut app, 56, 14);
        assert!(screen.contains("Mouse clicks work"));
        for _ in 0..10 {
            app.on_mouse(MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            });
        }
        let screen = render(&mut app, 56, 14);
        assert!(screen.contains("CONTROLS"));
        assert!(!screen.contains("NOTES"));
    }

    #[test]
    fn send_failure_keeps_draft_when_radio_worker_is_gone() {
        let (mut app, rx) = test_app();
        drop(rx);
        app.connected = Some("bob".into());
        type_text(&mut app, "hello");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.input.text, "hello");
        assert!(!app.items.iter().any(|item| item.kind == Kind::Mine));
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("radio worker is not running"));
        assert!(screen.contains("hello"));
    }

    #[test]
    fn link_events_update_chat_status_and_radio_error() {
        let (mut app, ev_tx, _rx) = test_app_with_events();
        ev_tx.send(LinkEvent::Connected { peer: "bob".into() }).unwrap();
        ev_tx.send(LinkEvent::Text { text: "hi there".into() }).unwrap();
        ev_tx.send(LinkEvent::Image { jpeg: jpeg_for_test() }).unwrap();
        ev_tx.send(LinkEvent::Notice("protocol: bad packet".into())).unwrap();
        app.drain_events();
        assert_eq!(app.connected.as_deref(), Some("bob"));
        let screen = render(&mut app, 100, 46);
        assert!(screen.contains("link up with bob"));
        assert!(screen.contains("BOB"));
        assert!(screen.contains("hi there"));
        assert!(screen.contains("[IMAGE 40×30 PX"));
        assert!(screen.contains("protocol: bad packet"));
        assert!(screen.contains("READY"));
        assert!(screen.contains(":: LINKED"));

        ev_tx
            .send(LinkEvent::Disconnected {
                reason: "timeout".into(),
            })
            .unwrap();
        app.drain_events();
        assert!(app.connected.is_none());
        let screen = render(&mut app, 100, 46);
        assert!(screen.contains("link closed (timeout) — searching again"));
        assert!(screen.contains("SEARCHING"));

        ev_tx
            .send(LinkEvent::Status(
                "advertising unavailable: denied — scanning to connect instead".into(),
            ))
            .unwrap();
        app.drain_events();
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("SCAN ONLY"));
        assert!(screen.contains(":: SCAN ONLY"));

        ev_tx
            .send(LinkEvent::Status("radio thread failed: boom".into()))
            .unwrap();
        app.drain_events();
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("RADIO ERROR"));
        assert!(screen.contains(":: RADIO ERROR"));
        assert!(screen.contains("radio: radio thread failed: boom"));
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
