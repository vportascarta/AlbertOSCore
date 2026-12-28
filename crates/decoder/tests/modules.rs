//! Un vrai module prend une image et ouvre un média, par le vrai décodeur.
//!
//! `cargo test -p albertos-decoder -- --ignored` ; demande `ffmpeg` et
//! `scripts/build-modules.sh`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use albertos_core::config::{Config, Module};
use albertos_core::database::Database;
use albertos_core::journal::Journal;
use albertos_core::media::{Kind, State as Progress};
use albertos_core::people::Who;
use albertos_core::reminder::Reminders;
use albertos_core::tool::ToolProvider;
use albertos_core::voice::{Lane, Speaker};
use albertos_core::{Error, Event};
use albertos_host::{Limits, Modules, State, digest};
use albertos_media::catalog::Catalog;
use albertos_media::decoder::Decoder;
use albertos_media::player::Player;
use albertos_media::shelf::Shelf;
use albertos_media::studio::Studio;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use wyoming::AudioFormat;

struct Mute;

#[async_trait::async_trait]
impl Speaker for Mute {
    async fn play(
        &self,
        _: Lane,
        mut audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        while audio.recv().await.is_some() {}
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg et les modules compilés"]
#[expect(clippy::too_many_lines, reason = "une seule histoire, de bout en bout")]
async fn un_module_montre_une_image_et_ouvre_un_media() {
    let folder = tempfile::tempdir().unwrap();
    let photo = folder.path().join("photo.jpg");
    let made = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180",
            "-frames:v",
            "1",
        ])
        .arg(&photo)
        .status();
    assert!(made.unwrap().success());
    let content = std::fs::read(&photo).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = [0; 1_024];
            let _read = stream.read(&mut head).await;
            let size = content.len();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n");
            drop(
                stream
                    .write_all(&[head.as_bytes(), &content].concat())
                    .await,
            );
        }
    });

    let file = folder.path().join("essai.wasm");
    std::fs::copy(albertos_test::module("essai"), &file).unwrap();
    let module = |hosts: &[String]| {
        let module = Module {
            enabled: true,
            hosts: hosts.to_vec(),
            approved: digest(&std::fs::read(&file).unwrap()),
            ..Module::default()
        };
        Config {
            modules: BTreeMap::from([("essai".to_owned(), module)]),
            ..Config::default()
        }
    };
    let (sender, _events) = mpsc::unbounded_channel::<Event>();
    let database = Database::open(&folder.path().join("history.db")).unwrap();
    let modules = Modules::new(
        folder.path(),
        &module(&[format!("127.0.0.1:{port} media")]),
        Limits::default(),
        sender.clone(),
        &Journal::default(),
        Reminders::open(database.clone(), sender).unwrap(),
    )
    .unwrap();
    let decoder = Decoder::new(folder.path().join("cameras.json"))
        .with_program(PathBuf::from(env!("CARGO_BIN_EXE_albertos-decoder")));
    let shelf = Shelf::new(database);
    let player = Player::new(decoder.clone(), Arc::new(Mute), shelf.clone());
    modules.set_studio(Studio {
        decoder,
        player: player.clone(),
        catalog: Catalog::new(player.clone(), shelf),
    });
    let watched = modules.clone();
    tokio::spawn(async move { watched.watch().await });
    let ready = async {
        while !modules
            .status()
            .iter()
            .any(|status| status.state == State::Running)
        {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(20), ready).await.unwrap();

    let url = format!("http://127.0.0.1:{port}/photo.jpg");
    let image = modules
        .call(&Who::Anyone, "essai__image", &json!(url))
        .await
        .unwrap();
    assert_eq!(image.summary, "true");
    // `media` ne donne pas `http`, et une autre adresse reste interdite.
    modules
        .call(&Who::Anyone, "essai__http", &json!(url))
        .await
        .unwrap_err();
    modules
        .call(&Who::Anyone, "essai__image", &json!("http://127.0.0.1:9/x"))
        .await
        .unwrap_err();

    // Une tâche que personne ne regarde n'ouvre rien à l'écran.
    let unseen = modules
        .call_unseen(&Who::Anyone, "essai__ouvre", &json!(url))
        .await
        .unwrap_err();
    assert!(unseen.message().contains("si la personne le demande"));
    assert_eq!(player.now().front(), None);
    let opened = modules
        .call(&Who::Anyone, "essai__ouvre", &json!(url))
        .await
        .unwrap();
    assert_ne!(opened.summary, "");
    let mut watch = player.watch();
    let shown = watch.wait_for(|playing| {
        let view = playing.view.as_ref();
        view.is_some_and(|now| now.state == Progress::Playing && now.picture.is_some())
    });
    let shown = timeout(Duration::from_secs(10), shown)
        .await
        .unwrap()
        .unwrap()
        .clone();
    let view = shown.view.unwrap();
    assert_eq!((view.kind, view.source.as_str()), (Kind::Photo, "Essai"));
}
