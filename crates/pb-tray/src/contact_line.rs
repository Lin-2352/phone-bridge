//! What is passing to or from the phone, as the tray fills it in. Home no longer draws a wire: a file on its way is a
//! row in the conversation. The types stay until the tray stops filling `HomeModel::passing`.
#![allow(dead_code)]

pub use crate::pages::home::Way;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassState {
    /// Waiting for the other side to accept.
    Waiting,
    Moving,
    Done,
    Failed,
}

/// One thing passing; `progress` is 0.0 to 1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passing {
    pub way: Way,
    pub progress: f32,
    pub state: PassState,
}
