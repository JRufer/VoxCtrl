//! A recording for notes has more than one voice in it. A VoxCtrl server
//! leaves out everyone but the user when it knows who is asking, so those
//! uploads must not say. In a file of its own because the client's id is set
//! once per process.

use std::io::{Read, Write};
use std::net::TcpListener;

use voxctrl_config::RemoteOpenAiConfig;
use voxctrl_inference::backend::{TranscribeRequest, TranscriptionBackend};
use voxctrl_inference::remote_openai::{set_client_id, CLIENT_HEADER};
use voxctrl_inference::RemoteOpenAiBackend;

/// The headers of one upload, in lower case.
fn headers_sent(backend: fn(RemoteOpenAiConfig) -> RemoteOpenAiBackend) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buffer = [0; 16 * 1024];
        loop {
            let n = socket.read(&mut buffer).unwrap();
            got.extend_from_slice(&buffer[..n]);
            let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let head = String::from_utf8_lossy(&got[..end]).to_lowercase();
            let length: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .expect("an upload of a known length")
                .parse()
                .unwrap();
            if n == 0 || got.len() >= end + 4 + length {
                let body = r#"{"text":"hello"}"#;
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                return head;
            }
        }
    });
    let config = RemoteOpenAiConfig { endpoint, api_key: Some("vx_key".into()), ..Default::default() };
    let request = TranscribeRequest { audio: vec![0.2; 16_000], ..Default::default() };
    assert_eq!(backend(config).transcribe(&request).unwrap().text, "hello");
    server.join().unwrap()
}

#[test]
fn a_room_is_uploaded_without_saying_whose_voice_to_keep() {
    set_client_id("this-computer".into());
    let dictation = headers_sent(RemoteOpenAiBackend::new);
    assert!(dictation.contains(&format!("{CLIENT_HEADER}: this-computer")), "{dictation}");
    let room = headers_sent(RemoteOpenAiBackend::for_room);
    assert!(!room.contains(CLIENT_HEADER), "{room}");
    assert!(room.contains("authorization: bearer vx_key"), "{room}");
}
