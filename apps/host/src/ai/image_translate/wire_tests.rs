use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

fn sample() -> String {
    // Bottom up, guard columns on both sides. The preview should show
    // opaque red over green. Neither blue guard pixel may leave the crop.
    let pixels = [
        255, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0,
    ];
    let url = vision::encode(3, 2, &pixels, [1, 0, 2, 2], &AtomicBool::new(false), false).unwrap();
    let preview = [0, 0, 255, 255, 0, 255, 0, 255];
    assert_eq!(
        vision::encode(1, 2, &preview, [0, 0, 1, 2], &AtomicBool::new(false), true).unwrap(),
        url
    );
    url
}

#[test]
fn index_request_is_visual_not_a_document_or_ocr_prompt() {
    let provider = official_provider();
    let prompt = prompt(0, "保留术语").unwrap();
    for model in &provider.models {
        let body = payload(&provider, model, &prompt, &sample(), false);
        assert_eq!(body["model"], model.id);
        assert_eq!(
            Destination::new(&provider, model).translation_url(),
            format!("{BASE}/chat/completions")
        );
        assert_eq!(body["temperature"], 0.0);
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], "user");
        let content = &messages[0]["content"];
        assert_eq!(content[0]["text"], prompt);
        assert!(prompt.contains("保留术语") && prompt.contains("简体中文"));
        assert_eq!(content[1]["type"], "image_url");
        let data = content[1]["image_url"]["url"].as_str().unwrap();
        let bytes = STANDARD
            .decode(data.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let mut png = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut decoded = vec![0; png.output_buffer_size().unwrap()];
        let size = png.next_frame(&mut decoded).unwrap();
        assert_eq!((size.width, size.height), (1, 2));
        assert_eq!(decoded, [255, 0, 0, 0, 255, 0]);
    }
}

#[test]
fn destination_changes_and_disabled_providers_block_before_io() {
    let mut s = ModelSettings::default();
    let (p, m) = route(&s).unwrap();
    let dest = Destination::new(p, m);
    let mut row = assignment(&s.providers, &s.assignments);
    row.model = SMALL_MODEL.into();
    s.assignments.push(row);
    let stopped = AtomicBool::new(true);
    assert_eq!(
        send(&s, &dest, "x", sample(), &stopped, |_| panic!()).unwrap_err(),
        "图片翻译模型已更改，请重新确认"
    );
    s.providers[1].enabled = false;
    assert!(route(&s).is_err());
}

fn exchange(responses: bool, status: &str, body: &'static str) -> (Result<String, String>, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut p = official_provider();
    p.base_url = format!("http://{}", listener.local_addr().unwrap());
    p.protocol = if responses {
        "openai-responses"
    } else {
        "openai-chat"
    }
    .into();
    p.connection.streaming = Some(!responses);
    p.connection.timeout_secs = Some(4);
    p.models[0].id = "my-vision".into();
    let request = ModelSettings {
        assignments: vec![Assignment {
            feature: FEATURE.into(),
            provider_id: p.id.clone(),
            model: p.models[0].id.clone(),
        }],
        providers: vec![p],
    };
    let status = status.to_owned();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let socket = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(4));
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut reader = BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut headers).unwrap() > 0);
            assert!(headers.len() < 8192);
        }
        let path = if responses {
            "/responses"
        } else {
            "/chat/completions"
        };
        assert!(headers.starts_with(&format!("POST {path} ")));
        let n: usize = headers
            .to_lowercase()
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        assert!(n < 8192);
        let mut bytes = vec![0; n];
        reader.read_exact(&mut bytes).unwrap();
        let packet: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(packet["model"], "my-vision");
        assert_eq!(packet["stream"], !responses);
        assert!(packet.get("chat_template_kwargs").is_none());
        if responses {
            assert_eq!(packet["input"][0]["content"][1]["image_url"], sample());
        } else {
            assert_eq!(
                packet["messages"][0]["content"][1]["image_url"]["url"],
                sample()
            );
        }
        write!(
            reader.get_mut(),
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    let (p, m) = route(&request).unwrap();
    let dest = Destination::new(p, m);
    assert_eq!(
        dest.translation_url(),
        format!(
            "{}/{}",
            p.base_url,
            if responses {
                "responses"
            } else {
                "chat/completions"
            }
        )
    );
    let mut chunks = String::new();
    let result = send(
        &request,
        &dest,
        "test",
        sample(),
        &AtomicBool::new(false),
        |s| chunks.push_str(s),
    );
    server.join().unwrap();
    (result, chunks)
}

#[test]
fn loopback_chat_sse_and_responses_json_deliver_only_translation() {
    let (sse, chunks) = exchange(
        false,
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"skip\",\"content\":\"你\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\ndata: [DONE]\n\n",
    );
    assert_eq!(sse.unwrap(), "你好");
    assert_eq!(chunks, "你好");
    let (json, chunks) = exchange(
        true,
        "200 OK",
        r#"{"output":[{"content":[{"type":"output_text","text":"明天见"}]}]}"#,
    );
    assert_eq!(json.unwrap(), "明天见");
    assert_eq!(chunks, "明天见");
}

#[test]
fn loopback_does_not_resend_after_404_or_accept_cutoff() {
    let (result, _) = exchange(false, "404 Not Found", "{}");
    assert!(result.unwrap_err().contains("未找到图片翻译"));
    let (result, chunks) = exchange(
        false,
        "200 OK",
        r#"{"choices":[{"message":{"content":"半句"},"finish_reason":"length"}]}"#,
    );
    assert!(result.is_err());
    assert_eq!(chunks, "半句");
}

#[test]
fn loopback_refuses_empty_answers_http_errors_and_partial_streams() {
    for (status, message) in [
        ("302 Found", "重定向"),
        ("413 Payload Too Large", "图片过大"),
        ("429 Too Many Requests", "请求频繁"),
    ] {
        let (result, chunks) = exchange(false, status, "do not expose server text");
        let error = result.unwrap_err();
        assert!(error.contains(message) && !error.contains("server text"));
        assert!(chunks.is_empty());
    }
    let (result, chunks) = exchange(true, "200 OK", r#"{"output":[]}"#);
    assert!(result.is_err() && chunks.is_empty());
    let (result, chunks) = exchange(
        false,
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"开头\"}}]}\n\n",
    );
    assert!(result.unwrap_err().contains("未完成"));
    assert_eq!(chunks, "开头");
}
