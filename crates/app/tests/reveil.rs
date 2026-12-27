//! Le mot de réveil de bout en bout : un faux micro qui le répète, les vrais moteurs, et
//! l'assistant qui doit se réveiller à chaque fois. Ignoré par défaut :
//!
//! ```sh
//! ALBERTOS_ENGINES=engines/target/release/albertos-engines ALBERTOS_VOIX=dossier \
//!     ALBERTOS_REVEIL=hey_jarvis.wav cargo test -p albertos --test reveil -- --ignored --nocapture
//! ```
//!
//! `ALBERTOS_VOIX` est un dossier `voice` d'appareil, avec Fluid Speech Pro et Hey Jarvis ;
//! `ALBERTOS_REVEIL`, « Hey Jarvis » en 16 kHz mono.

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use albertos::control::Control;
use albertos_core::{Event, Phase};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// Attend `phase` ; rend le temps passé.
async fn until(events: &mut mpsc::UnboundedReceiver<Event>, phase: Phase, what: &str) -> Duration {
    let start = Instant::now();
    let wait = async {
        while let Some(event) = events.recv().await {
            match event {
                Event::Phase(seen) if seen == phase => return,
                Event::Phase(seen) => println!("    {seen:?}"),
                Event::Failure(message) => println!("    échec : {message}"),
                _ => {}
            }
        }
    };
    timeout(Duration::from_secs(25), wait)
        .await
        .unwrap_or_else(|_| panic!("{what} : jamais {phase:?}"));
    start.elapsed()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les vrais modèles"]
async fn se_reveille_a_chaque_fois() {
    let variable = |name: &str| std::env::var(name).expect(name);
    let folder = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(variable("ALBERTOS_VOIX"), folder.path().join("voice")).unwrap();
    // Comme arecord : au rythme d'un vrai micro, un seul programme à la fois.
    let programs = folder.path().join("bin");
    std::fs::create_dir(&programs).unwrap();
    let recorder = programs.join("arecord");
    let script = format!(
        "#!/usr/bin/env python3\nimport fcntl,sys,time\nl=open({:?},'w')\n\
         try: fcntl.flock(l,fcntl.LOCK_EX|fcntl.LOCK_NB)\nexcept OSError: sys.exit('Device or resource busy')\n\
         s=open({:?},'rb').read()[44:]\ns=bytes(64000)+s+bytes(96000)\n\
         while True:\n for i in range(0,len(s),1600):\n  sys.stdout.buffer.write(s[i:i+1600]); sys.stdout.flush(); time.sleep(.05)\n",
        folder.path().join("micro"),
        variable("ALBERTOS_REVEIL"),
    );
    std::fs::write(&recorder, script).unwrap();
    std::fs::set_permissions(&recorder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (events, mut received) = mpsc::unbounded_channel();
    let control = Control::with_recorder(folder.path(), events, recorder).unwrap();
    let (commands, queue) = mpsc::channel(4);
    tokio::spawn(control.session().clone().run(queue));
    tokio::spawn(control.clone().background());
    control
        .change(|config| {
            "fluid-speech-pro".clone_into(&mut config.local.speech);
            "hey_jarvis".clone_into(&mut config.local.word);
        })
        .unwrap();
    control.refresh_voice().unwrap();
    for turn in 1..=3 {
        let waited = until(&mut received, Phase::Listening, &format!("réveil {turn}")).await;
        println!("réveil {turn} après {waited:?}");
        until(
            &mut received,
            Phase::Error,
            "le modèle de langage est absent",
        )
        .await;
    }
    // Coupé, il se tait ; repris, il revient.
    control.pause_wake(true).unwrap();
    while received.try_recv().is_ok() {}
    let silent = timeout(
        Duration::from_secs(9),
        until(&mut received, Phase::Listening, "coupé"),
    );
    assert!(silent.await.is_err(), "l'écoute est coupée");
    control.pause_wake(false).unwrap();
    let waited = until(&mut received, Phase::Listening, "reprise").await;
    println!("repris après {waited:?}");
    drop(commands);
}
