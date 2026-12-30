//! A request can be interrupted while reading the greeting, negotiating TLS
//! or waiting for the server. No GTK objects cross the worker boundary.
use crate::{Result, account::Server, transfer::CONNECTION};
use imap::Client;
use native_tls::{TlsConnector, TlsStream};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    cancelled: bool,
    socket: Option<TcpStream>,
}

#[derive(Clone, Default)]
pub struct Request(Arc<Mutex<State>>);

impl Request {
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap();
        state.cancelled = true;
        if let Some(socket) = state.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    pub fn cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }

    pub fn watch(&self, tcp: &TcpStream) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.cancelled {
            return Err(CONNECTION);
        }
        state.socket = Some(tcp.try_clone().map_err(|_| CONNECTION)?);
        Ok(())
    }
}

// imap::ClientBuilder installs no socket deadlines before its handshake.
// The unauthenticated Client exposes CAPABILITY but not STARTTLS.
fn starttls(tcp: TcpStream) -> Result<TcpStream> {
    let mut plain = Client::new(tcp);
    plain.read_greeting().map_err(|_| CONNECTION)?;
    if !plain
        .capabilities()
        .map_err(|_| CONNECTION)?
        .has_str("STARTTLS")
    {
        return Err(CONNECTION);
    }
    let mut tcp = plain.into_inner().map_err(|_| CONNECTION)?;
    tcp.write_all(b"A5 STARTTLS\r\n").map_err(|_| CONNECTION)?;
    let mut line = Vec::new();
    BufReader::new((&tcp).take(8192))
        .read_until(b'\n', &mut line)
        .map_err(|_| CONNECTION)?;
    match imap_proto::parser::parse_response(&line) {
        Ok((
            [],
            imap_proto::Response::Done {
                tag,
                status: imap_proto::Status::Ok,
                ..
            },
        )) if tag.as_bytes() == b"A5" => Ok(tcp),
        _ => Err(CONNECTION),
    }
}

pub type Stream = TlsStream<TcpStream>;

pub fn secure(
    server: &Server,
    timeout: Duration,
    request: &Request,
) -> Result<(Client<Stream>, TcpStream)> {
    let addresses = (server.host.as_str(), server.port)
        .to_socket_addrs()
        .map_err(|_| CONNECTION)?;
    let deadline = Instant::now() + timeout;
    let tcp = addresses
        .into_iter()
        .find_map(|address| {
            if request.cancelled() {
                return None;
            }
            TcpStream::connect_timeout(&address, deadline.checked_duration_since(Instant::now())?)
                .ok()
        })
        .ok_or(CONNECTION)?;
    tcp.set_read_timeout(Some(timeout))
        .map_err(|_| CONNECTION)?;
    tcp.set_write_timeout(Some(timeout))
        .map_err(|_| CONNECTION)?;
    request.watch(&tcp)?;
    let tcp = if server.ssl { tcp } else { starttls(tcp)? };
    let socket = tcp.try_clone().map_err(|_| CONNECTION)?;
    let tls = TlsConnector::new()
        .map_err(|_| CONNECTION)?
        .connect(&server.host, tcp)
        .map_err(|_| CONNECTION)?;
    let mut client = Client::new(tls);
    if server.ssl {
        client.read_greeting().map_err(|_| CONNECTION)?;
    }
    Ok((client, socket))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    #[test]
    fn silent_greetings_and_handshakes_time_out() {
        for ssl in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = Server {
                host: "127.0.0.1".into(),
                port,
                ssl,
                user: String::new(),
            };
            let start = Instant::now();
            let worker = thread::spawn(move || {
                secure(&server, Duration::from_millis(100), &Request::default()).is_err()
            });
            let (_silent, _) = listener.accept().unwrap();
            assert!(worker.join().unwrap());
            assert!(start.elapsed() < Duration::from_secs(3));
        }
    }
}
