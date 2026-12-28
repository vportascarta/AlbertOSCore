//! Échanges avec un faux serveur HTTP local.

use std::sync::Arc;

use albertos_core::Error;
use albertos_core::attachment::{Attachment, Reads, Sort};
use albertos_core::config::{Llm, LlmKind, Secret};
use albertos_core::provider::{
    Completion, LanguageModel, Message, SpeechToText, TextToSpeech, ToolSpec, Usage,
};
use albertos_llm::{Claude, OpenAi, language_model};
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
        json!({ "choices": [], "usage": { "prompt_tokens": 900, "completion_tokens": 12, "total_tokens": 950 } }),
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
    // La réflexion n'est comptée que dans le total.
    let usage = Usage {
        input: 900,
        output: 50,
    };
    assert_eq!(reply.usage, Some(usage));
    assert!(!reply.calls[1].arguments.is_object());

    let request = request.await.unwrap();
    assert!(String::from_utf8_lossy(&request).contains("Bearer cle"));
    let sent = body(&request);
    assert_eq!(sent["messages"][0]["role"], "system");
    assert_eq!(sent["tools"][0]["function"]["name"], "meteo");
}

/// Gemini signe ses appels d'outils, et refuse toute la demande si une signature manque.
#[tokio::test]
async fn openai_rend_les_signatures_de_gemini() {
    let google = json!({ "google": { "thought_signature": "scellé" } });
    // Deux appels ensemble : seul le premier est signé.
    let events = sse(&[
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "a", "extra_content": google,
            "function": { "name": "meteo", "arguments": "{}" } }] } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 1, "id": "b",
            "function": { "name": "meteo", "arguments": "{}" } }] }, "finish_reason": "tool_calls" }] }),
    ]) + "data: [DONE]\n\n";
    let (url, _request) = server("200 OK", events.as_bytes()).await;
    let model = OpenAi::new(&url, Secret::new("cle")).unwrap().model("m");
    let reply = ask(&model, &question()).await.0.unwrap();
    assert_eq!(reply.usage, None, "rien de compté, rien d'inventé");

    let mut messages = question();
    messages.push(Message::Assistant {
        text: reply.text,
        calls: reply.calls,
        state: reply.state,
    });
    for id in ["a", "b"] {
        messages.push(Message::Tool {
            id: id.to_owned(),
            content: "neige".to_owned(),
            failed: false,
        });
    }
    let done = sse(&[json!({ "choices": [{ "delta": { "content": "Il neige." } }] })])
        + "data: [DONE]\n\n";
    let (url, request) = server("200 OK", done.as_bytes()).await;
    let model = OpenAi::new(&url, Secret::new("cle")).unwrap().model("m");
    assert_eq!(ask(&model, &messages).await.0.unwrap().text, "Il neige.");
    let sent = body(&request.await.unwrap());
    let calls = &sent["messages"][2]["tool_calls"];
    assert_eq!(calls[0]["extra_content"], google);
    assert!(calls[1].get("extra_content").is_none());
    assert_eq!(sent["stream_options"]["include_usage"], true);
}

/// Un service strict refuse l'option qui demande le compte des tokens : on s'en passe.
#[tokio::test]
async fn openai_se_passe_du_compte() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let mut seen = Vec::new();
        for (status, reply) in [
            (
                "422 Unprocessable Entity",
                "extra_forbidden: stream_options".to_owned(),
            ),
            (
                "200 OK",
                sse(&[
                    json!({ "choices": [{ "delta": { "content": "Oui." }, "finish_reason": "stop" }] }),
                ]),
            ),
        ] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0; 16_384];
            let mut request = String::new();
            while !request.ends_with('}') {
                let count = stream.read(&mut buffer).await.unwrap();
                request.push_str(&String::from_utf8_lossy(&buffer[..count]));
            }
            seen.push(request.contains("stream_options"));
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                reply.len()
            );
            stream.write_all((head + &reply).as_bytes()).await.unwrap();
        }
        seen
    });
    let model = OpenAi::new(&url, Secret::default()).unwrap().model("m");
    assert_eq!(ask(&model, &question()).await.0.unwrap().text, "Oui.");
    assert_eq!(served.await.unwrap(), [true, false]);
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
        ..Llm::default()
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

/// Une image et un document partent avec la demande, dans un seul message.
#[tokio::test]
async fn les_pieces_partent_avec_la_demande() {
    let piece = |sort, name: &str, data: &[u8]| Attachment {
        name: name.to_owned(),
        sort,
        data: Arc::new(data.to_vec()),
        path: None,
    };
    let mut messages = question();
    let files = Message::Files {
        files: vec![
            piece(Sort::Image, "cour.png", b"\x89PNG"),
            piece(Sort::Document, "bail.pdf", b"%PDF"),
            piece(Sort::Sound, "note.wav", b"RIFF"),
        ],
        note: "À lire".to_owned(),
    };
    messages.insert(1, files);
    let done =
        sse(&[json!({ "choices": [{ "delta": { "content": "Oui" }, "finish_reason": "stop" }] })]);
    let (url, request) = server("200 OK", done.as_bytes()).await;
    let model = OpenAi::new(&url, Secret::default()).unwrap().model("m");
    ask(&model, &messages).await.0.unwrap();
    let sent = body(&request.await.unwrap());
    let sent = sent["messages"].as_array().unwrap();
    assert_eq!(sent.len(), 2);
    let parts = sent[1]["content"].as_array().unwrap();
    assert_eq!(
        parts[0]["image_url"]["url"],
        "data:image/png;base64,iVBORw=="
    );
    assert_eq!(
        parts[1]["file"]["file_data"],
        "data:application/pdf;base64,JVBERg=="
    );
    assert_eq!(parts[2]["input_audio"]["format"], "wav");
    assert_eq!(
        (&parts[3]["text"], &parts[4]["text"]),
        (&json!("À lire"), &json!("Météo à Québec ?"))
    );

    // Sans pièce à montrer, un simple texte, que tous les serveurs acceptent.
    messages[1] = Message::Files {
        files: Vec::new(),
        note: "Description".to_owned(),
    };
    let (url, request) = server("200 OK", done.as_bytes()).await;
    let model = OpenAi::new(&url, Secret::default()).unwrap().model("m");
    ask(&model, &messages).await.0.unwrap();
    let sent = body(&request.await.unwrap());
    assert_eq!(
        sent["messages"][1]["content"],
        "Description\n\nMétéo à Québec ?"
    );
}

#[tokio::test]
async fn claude_recoit_les_pieces() {
    let (url, request) = server("400 Bad Request", b"{}").await;
    let model = Claude::new(&url, &Secret::new("cle"), "claude-x").unwrap();
    let files = [
        (Sort::Image, &b"\xFF\xD8\xFF"[..]),
        (Sort::Document, b"%PDF"),
    ]
    .map(|(sort, data)| Attachment {
        name: "x".to_owned(),
        sort,
        data: Arc::new(data.to_vec()),
        path: None,
    });
    let messages = [
        Message::Files {
            files: files.to_vec(),
            note: "À lire".to_owned(),
        },
        Message::User("Quoi ?".to_owned()),
    ];
    drop(ask(&model, &messages).await);
    let sent = body(&request.await.unwrap());
    let blocks = &sent["messages"][0]["content"];
    assert_eq!(blocks[0]["source"]["media_type"], "image/jpeg");
    assert_eq!(
        (&blocks[1]["type"], &blocks[1]["source"]["data"]),
        (&json!("document"), &json!("JVBERg=="))
    );
    assert_eq!(blocks[2]["text"], "À lire");
}

/// La fiche d'Ollama dit ce que le modèle lit ; le réglage fait à la main l'emporte.
#[tokio::test]
async fn ce_que_lit_un_modele_se_demande_ou_se_regle() {
    let card = json!({ "capabilities": ["completion", "vision", "tools"] }).to_string();
    let (url, request) = server("200 OK", card.as_bytes()).await;
    let mut config = Llm {
        url: format!("{url}/v1"),
        model: "gemma3".to_owned(),
        ..Llm::default()
    };
    let model = language_model(&config).unwrap();
    let vision = Reads {
        image: true,
        ..Reads::default()
    };
    assert_eq!(model.reads().await, vision);
    // Une seule demande : le faux serveur n'en accepte pas deux.
    assert_eq!(model.reads().await, vision);
    assert!(model.takes_files() && model.online().is_none());
    let request = request.await.unwrap();
    assert!(request.starts_with(b"POST /api/show "));
    assert_eq!(body(&request)["model"], "gemma3");

    config.reads = Some(Reads::default());
    assert_eq!(
        language_model(&config).unwrap().reads().await,
        Reads::default()
    );
    config.url = "https://api.exemple.com/v1".to_owned();
    let online = language_model(&config).unwrap();
    assert!(!online.takes_files());
    assert_eq!(online.online().unwrap(), "api.exemple.com");
    config.files = true;
    assert!(language_model(&config).unwrap().takes_files());
}
