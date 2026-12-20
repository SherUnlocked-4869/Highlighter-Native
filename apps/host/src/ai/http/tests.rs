use super::*;
use crate::ai::{Fragment, stream};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, mpsc},
    thread,
};

const HEAD: &[u8] = b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\nContent-Type: text/event-stream\r\n\r\n";
const DELTA: &[u8] = b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n";
const WAIT: Duration = Duration::from_secs(5);

fn connect() -> (Provider, TcpListener) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    (
        Provider {
            enabled: true,
            base_url: format!("http://{}", server.local_addr().unwrap()),
            ..Default::default()
        },
        server,
    )
}

fn socket(server: TcpListener) -> TcpStream {
    let start = Instant::now();
    let socket = loop {
        if let Ok((socket, _)) = server.accept() {
            break socket;
        }
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(2));
    };
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(WAIT)).unwrap();
    socket
}

fn accept(server: TcpListener) -> TcpStream {
    let mut socket = socket(server);
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n{}") {
        let mut packet = [0; 2048];
        let n = socket.read(&mut packet).unwrap();
        assert_ne!(n, 0);
        bytes.extend_from_slice(&packet[..n]);
        assert!(bytes.len() <= 8192);
    }
    socket
}

fn await_release(released: impl Fn() -> bool) {
    let start = Instant::now();
    while !released() {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "live WinHTTP context"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn stop(partial: bool) {
    let (provider, server) = connect();
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = flag.clone();
    let (sent, received) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = request(
            &provider,
            &cancel,
            |_| Some(serde_json::json!({})),
            |chunk| {
                sent.send(chunk.to_vec()).unwrap();
                Ok(false)
            },
        );
        (result, transfer::released())
    });
    let mut socket = accept(server);
    if partial {
        socket.write_all(HEAD).unwrap();
        let mut block = DELTA.to_vec();
        block.resize(8191, b' ');
        block.push(b'\n');
        socket.write_all(b"2000\r\n").unwrap();
        socket.write_all(&block).unwrap();
        socket.write_all(b"\r\n").unwrap();
        let mut data = Vec::new();
        while data.len() < block.len() {
            data.extend(received.recv_timeout(WAIT).unwrap());
        }
        assert_eq!(data, block);
    }
    thread::sleep(Duration::from_millis(40));
    let start = Instant::now();
    flag.store(true, Ordering::Release);
    let signal = start.elapsed();
    while !worker.is_finished() && start.elapsed() < Duration::from_millis(2100) {
        thread::sleep(Duration::from_millis(1));
    }
    let forced = !worker.is_finished();
    if forced {
        let _ = socket.shutdown(std::net::Shutdown::Both);
    }
    let (result, released) = worker.join().unwrap();
    let elapsed = start.elapsed();
    println!(
        "partial={partial} forced={forced} signal_ns={} joined_us={}",
        signal.as_nanos(),
        elapsed.as_micros()
    );
    assert_eq!(result.unwrap_err(), "已停止生成");
    assert!(!forced && elapsed < Duration::from_secs(2));
    await_release(released);
}

#[test]
fn stop_without_headers_or_after_first_chunk() {
    stop(false);
    stop(true);
}

#[test]
fn small_sse_chunk_arrives_before_end_of_response() {
    small_chunk(true);
}

#[test]
fn abrupt_disconnect_after_small_fragment_is_not_a_success() {
    small_chunk(false);
}

fn small_chunk(stop: bool) {
    let (provider, server) = connect();
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = flag.clone();
    let (sent, received) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = stream::response(
            &provider,
            &cancel,
            |_| serde_json::json!({}),
            |delta| {
                if let Fragment::Answer(s) = delta {
                    let _ = sent.send(s.to_owned());
                }
            },
        );
        (result, transfer::released())
    });
    let mut socket = accept(server);
    socket.write_all(HEAD).unwrap();
    write!(socket, "{:x}\r\n", DELTA.len()).unwrap();
    socket.write_all(DELTA).unwrap();
    socket.write_all(b"\r\n").unwrap();
    let delta = received.recv_timeout(Duration::from_secs(2));
    if stop {
        flag.store(true, Ordering::Release);
    } else {
        // Close before the next chunk length or terminating zero.
        drop(socket);
    }
    let (result, released) = worker.join().unwrap();
    if stop {
        assert_eq!(result.unwrap_err(), "已停止生成");
    } else {
        assert!(result.is_err());
    }
    assert_eq!(delta.unwrap(), "ok");
    await_release(released);
}

#[test]
fn stop_while_waiting_for_tls_handshake() {
    let (mut provider, server) = connect();
    provider.base_url = provider.base_url.replace("http:", "https:");
    let flag = Arc::new(AtomicBool::new(false));
    let cancel = flag.clone();
    let worker = thread::spawn(move || {
        let result = request(&provider, &cancel, |_| None, |_| Ok(false));
        (result, transfer::released())
    });
    let mut socket = socket(server);
    let mut first = [0];
    socket.read_exact(&mut first).unwrap();
    assert_eq!(first[0], 22); // ClientHello, never send a server response.
    let start = Instant::now();
    flag.store(true, Ordering::Release);
    let (result, released) = worker.join().unwrap();
    assert_eq!(result.unwrap_err(), "已停止生成");
    assert!(start.elapsed() < Duration::from_secs(2));
    await_release(released);
}

#[test]
fn stream_accepts_done_but_not_disconnect_or_cancel_on_final_chunk() {
    for (done, stop) in [(false, false), (true, false), (true, true)] {
        let (provider, server) = connect();
        let worker = thread::spawn(move || {
            let mut observed = String::new();
            let cancel = AtomicBool::new(false);
            let result = stream::response(
                &provider,
                &cancel,
                |_| serde_json::json!({}),
                |delta| {
                    if let Fragment::Answer(s) = delta {
                        observed.push_str(s);
                        cancel.store(stop, Ordering::Release);
                    }
                },
            );
            (result, observed, transfer::released())
        });
        let mut socket = accept(server);
        socket.write_all(HEAD).unwrap();
        let mut body = DELTA.to_vec();
        if done {
            body.extend_from_slice(b"data: [DONE]\n\n");
        }
        write!(socket, "{:x}\r\n", body.len()).unwrap();
        socket.write_all(&body).unwrap();
        socket.write_all(b"\r\n0\r\n\r\n").unwrap();
        drop(socket);
        let (result, observed, released) = worker.join().unwrap();
        assert_eq!(observed, "ok");
        if stop {
            assert_eq!(result.unwrap_err(), "已停止生成");
        } else if done {
            assert_eq!(result.unwrap(), "ok");
        } else {
            assert_eq!(result.unwrap_err(), "连接中断，回答未完成");
        }
        await_release(released);
    }
}

#[test]
fn ocr_gateway_timeout_is_classified_before_reading_html() {
    let (provider, server) = connect();
    let relay = thread::spawn(move || {
        let mut socket = accept(server);
        socket.write_all(b"HTTP/1.1 504 Gateway Time-out\r\nContent-Type: text/html\r\nContent-Length: 7\r\nConnection: close\r\n\r\n<html/>").unwrap();
    });
    let result = request_until(
        &provider,
        &AtomicBool::new(false),
        Instant::now() + WAIT,
        |_| Some(serde_json::json!({})),
        |_| panic!("gateway HTML is not an OCR translation"),
    );
    relay.join().unwrap();
    assert_eq!(result.unwrap_err(), GATEWAY_TIMEOUT);
    await_release(transfer::released());
}

#[test]
fn ocr_deadline_caps_a_slow_reply_before_headers() {
    let (provider, server) = connect();
    let start = Instant::now();
    let worker = thread::spawn(move || {
        let result = request_until(
            &provider,
            &AtomicBool::new(false),
            start + Duration::from_millis(650),
            |_| Some(serde_json::json!({})),
            |_| Ok(false),
        );
        (result, transfer::released())
    });
    let _socket = accept(server);
    let (result, released) = worker.join().unwrap();
    assert_eq!(result.unwrap_err(), RESPONSE_TIMEOUT);
    assert!(start.elapsed() < WAIT);
    await_release(released);
}

#[test]
fn provider_timeout_still_applies_while_waiting_for_headers() {
    let (mut provider, server) = connect();
    provider.connection.timeout_secs = Some(1);
    let start = Instant::now();
    let worker = thread::spawn(move || {
        let result = request(
            &provider,
            &AtomicBool::new(false),
            |_| Some(serde_json::json!({})),
            |_| Ok(false),
        );
        (result, transfer::released())
    });
    let _socket = accept(server);
    let (result, released) = worker.join().unwrap();
    assert!(result.unwrap_err().contains("超时"));
    assert!(start.elapsed() < WAIT);
    await_release(released);
}

#[test]
#[ignore = "run in isolation to sample process resources"]
fn stop_benchmark() {
    for i in 0..3 {
        stop(i % 2 == 0);
    }
    println!("warm");
    thread::sleep(Duration::from_millis(300));
    for i in 0..20 {
        stop(i % 2 == 0);
    }
    println!("end");
    thread::sleep(Duration::from_secs(61));
}
