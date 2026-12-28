//! Un thème choisi à l'écran atteint les modules qui en demandent les couleurs.
//!
//! Compile d'abord les modules : `scripts/build-modules.sh`.

use std::time::Duration;

use albertos::control::Control;
use albertos::settings;
use albertos_core::config::{Config, Module};
use albertos_core::people::Who;
use albertos_core::theme::find;
use albertos_core::tool::ToolProvider;
use albertos_ui::{Logic, MainWindow};
use serde_json::{Value, json};
use slint::ComponentHandle;
use slint::platform::Platform;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

struct Offscreen;

impl Platform for Offscreen {
    fn create_window_adapter(
        &self,
    ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_theme_choisi_a_l_ecran_atteint_les_modules() {
    let folder = tempfile::tempdir().unwrap();
    let modules = folder.path().join("modules");
    std::fs::create_dir(&modules).unwrap();
    let wasm = albertos_test::module("essai");
    std::fs::copy(&wasm, modules.join("essai.wasm")).unwrap();
    let module = Module {
        enabled: true,
        approved: albertos_host::digest(&std::fs::read(wasm).unwrap()),
        ..Module::default()
    };
    let config = Config {
        modules: [("essai".to_owned(), module)].into(),
        ..Config::default()
    };
    config.save(folder.path()).unwrap();
    let (sender, _events) = mpsc::unbounded_channel();
    let control = Control::new(folder.path(), sender).unwrap();
    let watched = control.modules().clone();
    tokio::spawn(async move { watched.watch().await });

    let wears = async |theme: &str| {
        let wait = async {
            loop {
                let nothing = json!({});
                let call = control
                    .modules()
                    .call(&Who::Anyone, "essai__config", &nothing);
                if let Ok(answer) = call.await {
                    let seen: Value = serde_json::from_str(&answer.summary).unwrap();
                    if seen["theme"] == find(theme).colors() {
                        return;
                    }
                }
                sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(Duration::from_secs(20), wait).await.expect(theme);
    };
    wears("ocean").await;
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let ui = MainWindow::new().unwrap();
    settings::connect(&ui, &control);
    ui.global::<Logic>().invoke_choose_theme("clair".into());
    wears("clair").await;
}
