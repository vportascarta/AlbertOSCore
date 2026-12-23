//! Tests contre la bibliothèque Python officielle. Ils sont ignorés par défaut :
//! `WYOMING_PYTHON=/chemin/venv/bin/python cargo test -- --ignored`

use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
use std::time::Duration;

use tokio::sync::mpsc;
use wyoming::{AudioFormat, Client, SynthesizeOptions};

struct Server(Child, String);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn server() -> Server {
    let python = std::env::var("WYOMING_PYTHON").unwrap_or_else(|_| "python3".into());
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_server.py");
    let child = Command::new(python)
        .args([script, &port.to_string()])
        .spawn()
        .unwrap();
    let address = format!("127.0.0.1:{port}");
    let server = Server(child, address.clone());
    for _ in 0..200 {
        if TcpStream::connect(&address).is_ok() {
            return server;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("le faux service n'a pas démarré (pip install wyoming ?)");
}

fn audio(chunks: usize) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel(chunks.max(1));
    for _ in 0..chunks {
        tx.try_send(vec![0; 3200]).unwrap();
    }
    rx
}

#[tokio::test]
#[ignore = "demande Python et la bibliothèque wyoming"]
async fn description() {
    let server = server();
    let info = Client::new(&server.1).describe().await.unwrap();
    assert_eq!(info.asr_models, ["petit"]);
}

#[tokio::test]
#[ignore = "demande Python et la bibliothèque wyoming"]
async fn transcription() {
    let server = server();
    let mut partials = Vec::new();
    let result = Client::new(&server.1)
        .transcribe("fr", audio(10), |text| partials.push(text.to_owned()))
        .await
        .unwrap();
    assert_eq!(result.text, "allume le salon (32000 octets, fr)");
    assert_eq!(partials, ["allume"]);
}

#[tokio::test]
#[ignore = "demande Python et la bibliothèque wyoming"]
async fn erreur_pendant_l_envoi() {
    let server = server();
    // Le canal reste ouvert : l'erreur doit arriver sans attendre la fin de l'audio.
    let (tx, rx) = mpsc::channel(1);
    let client = Client::new(&server.1);
    let result = tokio::time::timeout(Duration::from_secs(5), client.transcribe("xx", rx, |_| {}))
        .await
        .expect("bloqué");
    drop(tx);
    assert_eq!(result.unwrap_err().service_code(), Some("bad-language"));
}

#[tokio::test]
#[ignore = "demande Python et la bibliothèque wyoming"]
async fn synthese() {
    let server = server();
    let (tx, mut rx) = mpsc::channel::<(AudioFormat, Vec<u8>)>(1);
    let client = Client::new(&server.1);
    let options = SynthesizeOptions {
        voice: Some("fr_FR-siwis-medium".into()),
        language: None,
    };
    let collect = async {
        let mut bytes = 0;
        while let Some((format, chunk)) = rx.recv().await {
            assert_eq!(format.rate, 22050);
            bytes += chunk.len();
        }
        bytes
    };
    let (result, bytes) = tokio::join!(client.synthesize("Bonjour, été !", &options, tx), collect);
    result.unwrap();
    assert_eq!(bytes, 3 * 2048);
}

#[tokio::test]
#[ignore = "demande Python et la bibliothèque wyoming"]
async fn pannes_de_synthese() {
    let server = server();
    let client = Client::new(&server.1).reply_timeout(Duration::from_millis(500));
    let say = |text: &'static str| {
        let client = client.clone();
        async move {
            let (tx, _rx) = mpsc::channel(8);
            client
                .synthesize(text, &SynthesizeOptions::default(), tx)
                .await
        }
    };
    assert!(say("erreur").await.unwrap_err().is_service());
    assert!(say("ferme").await.unwrap_err().is_closed());
    assert!(say("lent").await.unwrap_err().is_timeout());
}

#[tokio::test]
#[ignore = "demande Python et la bibliothèque wyoming"]
async fn mot_de_reveil() {
    let server = server();
    let client = Client::new(&server.1);
    let found = client.detect(&["ok_nabu"], audio(2)).await.unwrap();
    assert_eq!(found.unwrap().name.as_deref(), Some("ok_nabu"));
    assert_eq!(client.detect(&[], audio(1)).await.unwrap(), None);
}
