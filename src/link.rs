//! Messages between the desktop UI and the radio worker.

/// Events from the radio worker to the UI.
#[derive(Debug, Clone)]
pub enum LinkEvent {
    /// One line for the status bar, e.g. "looking for another device...".
    Status(String),
    /// A session is open and both sides said hello.
    Connected {
        peer: String,
    },
    /// A session ended after it was connected.
    Disconnected {
        reason: String,
    },
    Text {
        text: String,
    },
    Image {
        jpeg: Vec<u8>,
    },
    /// A non-fatal note for the chat, e.g. a protocol error.
    Notice(String),
}

/// Commands from the UI to the radio worker.
#[derive(Debug)]
pub enum Outgoing {
    Text(String),
    /// Already compressed JPEG bytes.
    Image(Vec<u8>),
    Shutdown,
}
