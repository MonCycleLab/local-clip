use rand::{rngs::OsRng, RngCore};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

use crate::crypto::{self, CryptoError, Psk, SessionKey};
use crate::protocol::Message;

const MAGIC: &[u8; 4] = b"LCLP";
/// Plaintext handshake version. Bumped together with the app protocol so a
/// v1 peer is rejected before it can ever reach "online" (plan §3.1).
pub const HANDSHAKE_VERSION: u32 = 2;
/// Largest encrypted frame we send or accept; fits a 32 MiB image after
/// base64 inflation.
pub const MAX_FRAME_BYTES: usize = 48 * 1024 * 1024;
/// Bytes an encrypted frame adds to its JSON plaintext (12 B nonce + 16 B tag).
pub const FRAME_OVERHEAD: usize = 12 + 16;

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("peer sent wrong magic bytes (not a LocalClip peer)")]
    BadMagic,
    #[error("peer speaks handshake version {0}, we speak {1}")]
    VersionMismatch(u32, u32),
    #[error("frame of {0} bytes exceeds maximum")]
    FrameTooLarge(u32),
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
    #[error("malformed message JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("connection closed by peer mid-frame")]
    UnexpectedEof,
}

/// A TcpStream after a successful PSK handshake. Provides sender/receiver
/// halves that can be used concurrently from different tasks.
pub struct EncryptedStream {
    inner: TcpStream,
    key: SessionKey,
    conn_id: [u8; 32],
}

impl EncryptedStream {
    /// Same on both ends of this connection (plan D36).
    pub fn conn_id(&self) -> [u8; 32] {
        self.conn_id
    }

    /// Consume the stream and produce independently-usable reader/writer halves.
    pub fn split(self) -> (EncryptedReader, EncryptedWriter) {
        let (rd, wr) = self.inner.into_split();
        (
            EncryptedReader { inner: rd, key: self.key },
            EncryptedWriter { inner: wr, key: self.key },
        )
    }

    pub fn peer_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        self.inner.peer_addr()
    }
}

pub struct EncryptedReader {
    inner: OwnedReadHalf,
    key: SessionKey,
}

pub struct EncryptedWriter {
    inner: OwnedWriteHalf,
    key: SessionKey,
}

impl EncryptedReader {
    pub async fn recv(&mut self) -> Result<Message, TransportError> {
        let mut len_buf = [0u8; 4];
        read_exact(&mut self.inner, &mut len_buf).await?;
        let len = u32::from_le_bytes(len_buf);
        if (len as usize) > MAX_FRAME_BYTES {
            return Err(TransportError::FrameTooLarge(len));
        }
        let mut frame = vec![0u8; len as usize];
        read_exact(&mut self.inner, &mut frame).await?;
        let plaintext = crypto::decrypt(&self.key, &frame)?;
        let msg = serde_json::from_slice(&plaintext)?;
        Ok(msg)
    }
}

impl EncryptedWriter {
    pub async fn send(&mut self, msg: &Message) -> Result<(), TransportError> {
        let plaintext = serde_json::to_vec(msg)?;
        let frame = crypto::encrypt(&self.key, &plaintext);
        if frame.len() > MAX_FRAME_BYTES {
            return Err(TransportError::FrameTooLarge(frame.len() as u32));
        }
        self.inner.write_all(&(frame.len() as u32).to_le_bytes()).await?;
        self.inner.write_all(&frame).await?;
        self.inner.flush().await?;
        Ok(())
    }
}

#[cfg(test)]
impl EncryptedWriter {
    /// Test helper: send an arbitrary JSON document as one encrypted frame
    /// (e.g. a message type this build doesn't know).
    pub(crate) async fn send_raw_json(&mut self, json: &[u8]) -> Result<(), TransportError> {
        let frame = crypto::encrypt(&self.key, json);
        self.inner.write_all(&(frame.len() as u32).to_le_bytes()).await?;
        self.inner.write_all(&frame).await?;
        self.inner.flush().await?;
        Ok(())
    }
}

/// Internal helper trait avoiding duplicate read_exact impls for both halves.
trait AsyncReadExactExt {
    async fn read_buf_exact(&mut self, buf: &mut [u8]) -> Result<(), TransportError>;
}

impl AsyncReadExactExt for TcpStream {
    async fn read_buf_exact(&mut self, buf: &mut [u8]) -> Result<(), TransportError> {
        read_exact_inner(self, buf).await
    }
}

impl AsyncReadExactExt for OwnedReadHalf {
    async fn read_buf_exact(&mut self, buf: &mut [u8]) -> Result<(), TransportError> {
        read_exact_inner(self, buf).await
    }
}

async fn read_exact_inner<R: AsyncReadExt + Unpin>(
    r: &mut R,
    buf: &mut [u8],
) -> Result<(), TransportError> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = r.read(&mut buf[filled..]).await?;
        if n == 0 {
            return Err(TransportError::UnexpectedEof);
        }
        filled += n;
    }
    Ok(())
}

async fn read_exact<R: AsyncReadExactExt>(r: &mut R, buf: &mut [u8]) -> Result<(), TransportError> {
    r.read_buf_exact(buf).await
}

/// Perform the simple PSK handshake.
///
/// Both sides exchange `MAGIC || version || nonce` and then derive the session
/// key from the PSK and the two nonces (sorted, so role-independent).
///
/// The handshake itself is unencrypted — the nonces are public — but the PSK
/// never crosses the wire, and any peer without the same PSK cannot decrypt
/// the very first encrypted frame we attempt to exchange afterward.
pub async fn handshake(stream: TcpStream, psk: &Psk) -> Result<EncryptedStream, TransportError> {
    let mut our_nonce = [0u8; 16];
    OsRng.fill_bytes(&mut our_nonce);
    handshake_with_nonce(stream, psk, our_nonce).await
}

/// [`handshake`] with a chosen nonce. Tests use it to pick which of two
/// connections gets the smaller `conn_id`.
pub(crate) async fn handshake_with_nonce(
    mut stream: TcpStream,
    psk: &Psk,
    our_nonce: [u8; 16],
) -> Result<EncryptedStream, TransportError> {
    // Send our half.
    let mut hello = Vec::with_capacity(4 + 4 + 16);
    hello.extend_from_slice(MAGIC);
    hello.extend_from_slice(&HANDSHAKE_VERSION.to_le_bytes());
    hello.extend_from_slice(&our_nonce);
    stream.write_all(&hello).await?;
    stream.flush().await?;

    // Receive theirs.
    let mut their_hello = [0u8; 4 + 4 + 16];
    read_exact(&mut stream, &mut their_hello).await?;
    if &their_hello[..4] != MAGIC {
        return Err(TransportError::BadMagic);
    }
    let their_version = u32::from_le_bytes(their_hello[4..8].try_into().unwrap());
    if their_version != HANDSHAKE_VERSION {
        return Err(TransportError::VersionMismatch(their_version, HANDSHAKE_VERSION));
    }
    let mut their_nonce = [0u8; 16];
    their_nonce.copy_from_slice(&their_hello[8..]);

    let key = crypto::derive_session_key(psk, &our_nonce, &their_nonce);
    let conn_id = crypto::conn_id(&our_nonce, &their_nonce);
    Ok(EncryptedStream { inner: stream, key, conn_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::derive_psk;
    use crate::protocol::{make_text_update, ClipPayload, Message};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn two_peers_exchange_a_message() {
        let psk = derive_psk("427315").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let psk2 = psk;

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let enc = handshake(stream, &psk2).await.unwrap();
            let (mut r, _w) = enc.split();
            let m = r.recv().await.unwrap();
            match m {
                Message::ClipUpdate { payload: ClipPayload::Text { text }, .. } => text,
                _ => panic!("unexpected variant"),
            }
        });

        let client_stream = TcpStream::connect(addr).await.unwrap();
        let enc = handshake(client_stream, &psk).await.unwrap();
        let (_r, mut w) = enc.split();
        let msg = make_text_update(&"client".to_string(), 1, "ping".into());
        w.send(&msg).await.unwrap();

        let received = server.await.unwrap();
        assert_eq!(received, "ping");
    }

    #[tokio::test]
    async fn both_ends_compute_the_same_conn_id() {
        let psk = derive_psk("427315").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            handshake(stream, &psk).await.unwrap().conn_id()
        });
        let client = handshake(TcpStream::connect(addr).await.unwrap(), &psk).await.unwrap();
        let server_id = server.await.unwrap();
        assert_eq!(client.conn_id(), server_id);
        assert_ne!(server_id, [0u8; 32]);
    }

    #[tokio::test]
    async fn handshake_rejects_v1_peer() {
        let psk = derive_psk("427315").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            handshake(stream, &psk).await.map(|_| ())
        });
        // A v1 peer: same magic, handshake version 1.
        let mut client = TcpStream::connect(addr).await.unwrap();
        let mut hello = Vec::new();
        hello.extend_from_slice(MAGIC);
        hello.extend_from_slice(&1u32.to_le_bytes());
        hello.extend_from_slice(&[7u8; 16]);
        client.write_all(&hello).await.unwrap();
        match server.await.unwrap() {
            Err(TransportError::VersionMismatch(1, 2)) => {}
            other => panic!("expected VersionMismatch(1, 2), got {other:?}"),
        }
    }

    #[tokio::test]
    async fn wrong_psk_breaks_decryption() {
        let server_psk = derive_psk("111111").unwrap();
        let client_psk = derive_psk("222222").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let enc = handshake(stream, &server_psk).await.unwrap();
            let (mut r, _w) = enc.split();
            r.recv().await
        });

        let client_stream = TcpStream::connect(addr).await.unwrap();
        let enc = handshake(client_stream, &client_psk).await.unwrap();
        let (_r, mut w) = enc.split();
        let msg = make_text_update(&"client".to_string(), 1, "ping".into());
        w.send(&msg).await.unwrap();

        let result = server.await.unwrap();
        assert!(result.is_err());
    }
}
