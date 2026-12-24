//! Échanges avec un faux serveur HTTP local.

use albertos_core::Error;
use albertos_core::config::{Llm, LlmKind, Secret};
use albertos_core::provider::{
    Completion, LanguageModel, Message, SpeechToText, TextToSpeech, ToolSpec,
};
use albertos_llm::{Claude, OpenAi};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

/// Répond une fois `body` et rend la requête reçue.
async fn server(status: &str, body: &[u8]) -> (String, oneshot::Receiver<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = oneshot::channel();
    let mut reply = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    reply.extend_from_slice(body);
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        loop {
            let mut buffer = [0; 4096];
            let count = stream.read(&mut buffer).await.unwrap();
            request.extend_from_slice(&buffer[..count]);
            let text = String::from_utf8_lossy(&request).to_lowercase();
            let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") else {
                continue;
            };
            let length = text
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |length| length.trim().parse::<usize>().unwrap());
            if request.len() >= end + 4 + length || count == 0 {
                break;
            }
        }
        stream.write_all(&reply).await.unwrap();
        stream.shutdown().await.unwrap();
        drop(sender.send(request));
    });
    (address, receiver)
}

fn body(request: &[u8]) -> Value {
    let start = request
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .unwrap();
    serde_json::from_slice(&request[start + 4..]).unwrap()
}

fn tool() -> ToolSpec {
    ToolSpec {
        name: "meteo".to_owned(),
        description: "Météo".to_owned(),
        parameters: json!({ "type": "object", "properties": { "ville": { "type": "string" } } }),
        acts: false,
    }
}

fn question() -> Vec<Message> {
    vec![
        Message::System("Consignes".to_owned()),
        Message::User("Météo à Québec ?".to_owned()),
    ]
}

async fn ask(
    model: &dyn LanguageModel,
    messages: &[Message],
) -> (Result<Completion, Error>, String) {
    let mut heard = String::new();
    let result = model
        .complete(messages, &[tool()], &mut |text: &str| heard.push_str(text))
        .await;
    (result, heard)
}

fn sse(events: &[Value]) -> String {
    let lines: Vec<String> = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    lines.concat()
}

#[tokio::test]
async fn openai_texte_et_outils() {
    let part = |delta: Value| json!({ "choices": [{ "delta": delta }] });
    let call = |index: u8, id: Option<&str>, name: Option<&str>, arguments: &str| {
        part(json!({ "tool_calls": [{ "index": index, "id": id,
            "function": { "name": name, "arguments": arguments } }] }))
    };
    let events = sse(&[
        part(json!({ "content": "Je " })),
        part(json!({ "content": "regarde." })),
        call(0, Some("a"), Some("meteo"), "{\"ville\":"),
        call(0, None, None, "\"Québec\"}"),
        // Même index, autre identifiant : c'est un deuxième appel.
        call(0, Some("b"), Some("meteo"), "{cassé"),
        json!({ "choices": [], "usage": {} }),
    ]) + "data: [DONE]\n\n";
    let (url, request) = server("200 OK", events.as_bytes()).await;
    let model = OpenAi::new(&url, Secret::new("cle")).unwrap().model("m");
    let (reply, heard) = ask(&model, &question()).await;
    let reply = reply.unwrap();
    assert_eq!(
        (reply.text.as_str(), heard.as_str()),
        ("Je regarde.", "Je regarde.")
    );
    assert_eq!(reply.calls[0].arguments, json!({ "ville": "Québec" }));
    assert_eq!(reply.calls[1].id, "b");
    assert!(!reply.calls[1].arguments.is_object());

    let request = request.await.unwrap();
    assert!(String::from_utf8_lossy(&request).contains("Bearer cle"));
    let sent = body(&request);
    assert_eq!(sent["messages"][0]["role"], "system");
    assert_eq!(sent["tools"][0]["function"]["name"], "meteo");
}

#[tokio::test]
async fn openai_pannes() {
    for (status, reply) in [
        ("401 Unauthorized", "{}".to_owned()),
        ("200 OK", sse(&[json!({ "error": { "message": "plein" } })])),
        (
            "200 OK",
            sse(&[json!({ "choices": [{ "delta": { "content": "Il" } }] })]),
        ),
        ("200 OK", "data: pas du json\n\n".to_owned()),
    ] {
        let (url, _request) = server(status, reply.as_bytes()).await;
        let model = OpenAi::new(&url, Secret::default()).unwrap();
        assert!(
            ask(&model, &question()).await.0.unwrap_err().is_provider(),
            "{reply}"
        );
    }
    OpenAi::new("pas une adresse", Secret::default()).unwrap_err();
}

#[tokio::test]
async fn openai_voix() {
    let (url, request) = server("200 OK", br#"{"text":" Bonjour "}"#).await;
    let service = OpenAi::new(&url, Secret::default())
        .unwrap()
        .model("whisper")
        .language("fr");
    let (sender, audio) = mpsc::channel(4);
    sender.send(vec![1, 2, 3, 4]).await.unwrap();
    drop(sender);
    assert_eq!(service.transcribe(audio).await.unwrap(), "Bonjour");
    let request = request.await.unwrap();
    assert!(request.windows(4).any(|part| part == b"RIFF"));

    let (url, _request) = server("200 OK", &[1, 0, 2, 0, 3, 0]).await;
    let service = OpenAi::new(&url, Secret::default()).unwrap();
    let (sender, mut audio) = mpsc::channel(4);
    service.synthesize("Bonjour", sender).await.unwrap();
    let mut heard = Vec::new();
    while let Some((format, chunk)) = audio.recv().await {
        assert_eq!(format.rate, 24_000);
        heard.extend(chunk);
    }
    assert_eq!(heard, [1, 0, 2, 0, 3, 0]);
}

fn claude_events(blocks: &[(Value, Value)], stop: &str) -> String {
    let mut events = vec![json!({ "type": "message_start", "message": {
        "id": "msg", "type": "message", "role": "assistant", "model": "claude-opus-5-6",
        "content": [], "stop_reason": null, "stop_sequence": null,
        "usage": { "input_tokens": 1, "output_tokens": 1 } } })];
    for (index, (block, delta)) in blocks.iter().enumerate() {
        events
            .push(json!({ "type": "content_block_start", "index": index, "content_block": block }));
        events.push(json!({ "type": "content_block_delta", "index": index, "delta": delta }));
        events.push(json!({ "type": "content_block_stop", "index": index }));
    }
    events.push(json!({ "type": "message_delta",
        "delta": { "stop_reason": stop, "stop_sequence": null }, "usage": { "output_tokens": 9 } }));
    events.push(json!({ "type": "message_stop" }));
    let lines: Vec<String> = events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    lines.concat()
}

#[tokio::test]
async fn claude_outils_et_reflexion() {
    let events = claude_events(
        &[
            (
                json!({ "type": "thinking", "thinking": "", "signature": "" }),
                json!({ "type": "signature_delta", "signature": "scellé" }),
            ),
            (
                json!({ "type": "text", "text": "" }),
                json!({ "type": "text_delta", "text": "Je regarde." }),
            ),
            (
                json!({ "type": "tool_use", "id": "t1", "name": "meteo", "input": {} }),
                json!({ "type": "input_json_delta", "partial_json": "{\"ville\":\"Québec\"}" }),
            ),
        ],
        "tool_use",
    );
    let (url, request) = server("200 OK", events.as_bytes()).await;
    let config = Llm {
        kind: LlmKind::Claude,
        url,
        model: "claude-opus-5-6".to_owned(),
        api_key: Secret::new("cle"),
    };
    let (reply, heard) = ask(
        albertos_llm::language_model(&config).unwrap().as_ref(),
        &question(),
    )
    .await;
    let reply = reply.unwrap();
    assert_eq!(heard, "Je regarde.");
    assert_eq!(reply.calls[0].arguments, json!({ "ville": "Québec" }));
    assert_eq!(body(&request.await.unwrap())["system"], "Consignes");

    // Au tour suivant, la réflexion revient intacte et les résultats sont groupés.
    let done = claude_events(
        &[(
            json!({ "type": "text", "text": "" }),
            json!({ "type": "text_delta", "text": "Il neige." }),
        )],
        "end_turn",
    );
    let (url, request) = server("200 OK", done.as_bytes()).await;
    let model = Claude::new(&url, &Secret::new("cle"), "claude-opus-5-6").unwrap();
    let mut messages = question();
    messages.push(Message::Assistant {
        text: reply.text,
        calls: reply.calls,
        state: reply.state,
    });
    for id in ["t1", "t2"] {
        messages.push(Message::Tool {
            id: id.to_owned(),
            content: "neige".to_owned(),
            failed: id == "t2",
        });
    }
    assert_eq!(ask(&model, &messages).await.0.unwrap().text, "Il neige.");
    let sent = body(&request.await.unwrap());
    assert_eq!(sent["messages"][1]["content"][0]["signature"], "scellé");
    assert_eq!(sent["messages"].as_array().unwrap().len(), 3);
    assert_eq!(sent["messages"][2]["content"][1]["is_error"], true);
}

#[tokio::test]
async fn claude_refus() {
    let events = claude_events(&[], "refusal");
    let (url, _request) = server("200 OK", events.as_bytes()).await;
    let model = Claude::new(&url, &Secret::new("cle"), "claude-opus-5-6").unwrap();
    assert!(ask(&model, &question()).await.0.unwrap_err().is_provider());
}
