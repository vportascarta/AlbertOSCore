//! Démonstration d'AlbertOS, sans service externe ni matériel.
//!
//! ```text
//! albertos-demo [essayer]      ouvre l'application sur une maison imaginaire
//! albertos-demo verifier       joue chaque widget, outil et réponse, et vérifie
//! albertos-demo film FICHIER   filme une conversation avec la vraie interface
//! albertos-demo images DOSSIER photographie chaque écran
//! albertos-demo module FICHIER essaie un module, voir docs/modules.md
//! albertos-demo serveur        garde l'administration ouverte, conversations jouées
//! ```
//!
//! `scripts/demo.sh` prépare tout et lance ces commandes.

mod bench;
mod camera;
mod check;
mod film;
mod photos;
mod scenario;
mod services;
mod stage;

use std::path::PathBuf;

use albertos_core::voice::Command;
use anyhow::{Context, bail, ensure};

use crate::services::Pace;
use crate::stage::Stage;

/// Adresse de l'administration pendant la démonstration, à côté de celle d'un AlbertOS
/// déjà ouvert sur ce poste.
const ADMIN: &str = "127.0.0.1:8480";
/// Libre : la vérification n'ouvre pas la page.
const NO_ADMIN: &str = "127.0.0.1:0";

fn target(mut arguments: impl Iterator<Item = String>) -> anyhow::Result<PathBuf> {
    let path = arguments.next().context("indique où écrire")?;
    Ok(path.into())
}

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let command = arguments.next().unwrap_or_else(|| "essayer".to_owned());
    let module = std::env::var_os("ALBERTOS_DEMO_MODULE").map_or_else(
        || PathBuf::from("modules/target/wasm32-wasip2/release/demo.wasm"),
        PathBuf::from,
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _context = runtime.enter();
    let open = |admin: &str| runtime.block_on(Stage::new(module.clone(), admin, Pace::Hurried));
    match command.as_str() {
        "essayer" => runtime.block_on(async {
            let folder = stage::prepare(&module, ADMIN, Pace::Natural).await?;
            println!("Administration : https://{ADMIN}   code : {}", stage::CODE);
            let program = std::env::current_exe()?.with_file_name("albertos");
            let status = tokio::process::Command::new(program)
                .env("ALBERTOS_DATA", folder.path())
                .status()
                .await
                .context("compile d'abord albertos")?;
            ensure!(status.success(), "l'application s'est arrêtée : {status}");
            Ok(())
        }),
        "verifier" => runtime.block_on(check::run(&mut open(NO_ADMIN)?)),
        "film" => film::shoot(&runtime, open(NO_ADMIN)?, &target(arguments)?),
        "images" => photos::shoot(&runtime, open(NO_ADMIN)?, &target(arguments)?),
        "serveur" => {
            let mut stage = open(ADMIN)?;
            runtime.block_on(async {
                for case in &scenario::CASES {
                    stage.play(Command::Ask(case.ask.to_owned())).await?;
                }
                println!("https://{ADMIN}   code : {}", stage::CODE);
                stage.control.serve_admin().await?;
                Ok(())
            })
        }
        "module" => {
            if let Some((cards, image, small)) = runtime.block_on(bench::run(arguments))? {
                bench::draw(cards, &image, small)?;
            }
            Ok(())
        }
        "micro" => Ok(runtime.block_on(services::microphone(std::io::stdout()))?),
        other => bail!("commande inconnue : {other}"),
    }
}
