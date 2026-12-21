//! One window only, on Linux: the first copy listens on a socket in the runtime folder and a second one tells it what
//! to do (come forward, or quit when an update replaces it) instead of opening. The thread waits in `accept`, so a
//! copy that nobody talks to costs nothing.

use std::{
    io::{Read as _, Write as _},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    time::Duration,
};

pub enum Message {
    Raise,
    Quit,
}

fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("talis-notes.sock")
}

/// Tells the copy that is running; false if there is none.
pub fn tell(word: &str) -> bool {
    UnixStream::connect(socket()).and_then(|mut s| s.write_all(word.as_bytes())).is_ok()
}

/// Asks the running copy to quit and waits until it has (an update replaces the program under it).
pub fn stop() {
    if tell("quit") {
        for _ in 0..150 {
            if UnixStream::connect(socket()).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// `Err(())` if another copy is running and was told to come forward; otherwise this one is the first, and the
/// receiver brings what the next ones say.
pub fn claim() -> Result<Option<async_channel::Receiver<Message>>, ()> {
    if tell("raise") {
        return Err(());
    }
    let path = socket();
    // Nobody answered: whatever file is there was left by a copy that did not close well.
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return Ok(None) };
    let (send, receive) = async_channel::unbounded();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut word = String::new();
            let _ = stream.take(16).read_to_string(&mut word);
            let _ = send.send_blocking(if word == "quit" { Message::Quit } else { Message::Raise });
        }
    });
    Ok(Some(receive))
}

/// Leaves the socket for the next copy to find free.
pub fn release() {
    let _ = std::fs::remove_file(socket());
}
