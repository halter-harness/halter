//! A host on the test machine that keeps every request, so a test sees what reached it.

use std::io::{BufRead, BufReader, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// The host. It goes away when this is dropped.
pub(crate) struct Witness {
    pub(crate) address: SocketAddr,
    /// The first line and the headers of every request so far.
    heads: Arc<Mutex<Vec<String>>>,
    stops: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Witness {
    /// A host that answers every request with `page`.
    pub(crate) fn serving(page: &'static str) -> Witness {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port is free");
        let address = listener.local_addr().expect("a listener has an address");
        let heads = Arc::<Mutex<Vec<String>>>::default();
        let stops = Arc::<AtomicBool>::default();
        let (kept, stopped) = (Arc::clone(&heads), Arc::clone(&stops));
        let thread = thread::spawn(move || {
            while let Ok((connection, _)) = listener.accept() {
                if stopped.load(Ordering::Acquire) {
                    return;
                }
                let head = read_head(&connection);
                kept.lock().expect("no holder panics").push(head);
                answer(connection, page);
            }
        });
        Witness {
            address,
            heads,
            stops,
            thread: Some(thread),
        }
    }

    pub(crate) fn heads(&self) -> Vec<String> {
        self.heads.lock().expect("no holder panics").clone()
    }
}

impl Drop for Witness {
    fn drop(&mut self) {
        self.stops.store(true, Ordering::Release);
        // Wakes the thread, which waits for a connection.
        let woken = TcpStream::connect(self.address);
        if let (Ok(_), Some(thread)) = (woken, self.thread.take()) {
            // It only fails when it panicked, which already failed the test that waits for it.
            let _ = thread.join();
        }
    }
}

fn read_head(connection: &TcpStream) -> String {
    let lines = BufReader::new(connection).lines().map_while(Result::ok);
    let head: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
    head.join("\n")
}

fn answer(mut connection: TcpStream, page: &str) {
    let answer = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    // A client that left early has nothing to read the answer.
    let _ = connection.write_all(answer.as_bytes());
}
