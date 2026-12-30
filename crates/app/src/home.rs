//! Ce qui attend la personne, montré à l'accueil des réglages, à l'écran comme dans
//! l'administration : ce qui manque pour bien commencer, un accord à donner, une panne.

use albertos_admin::device::Step;
use albertos_admin::{Backend, Todo};
use albertos_core::config::{Config, Llm, Secret};
use albertos_core::people::{base_of, copy_for, owner_of};
use albertos_host::{State as Condition, Status};
use albertos_i18n::tr;

use crate::control::Control;
use crate::helper::Helper;
use crate::{system, update};

/// Tâche qui ouvre la page `page`, et `inside` dans cette page.
fn todo(
    page: &'static str,
    inside: &str,
    title: impl Into<String>,
    about: impl Into<String>,
    button: &str,
) -> Todo {
    Todo {
        page,
        inside: inside.to_owned(),
        title: title.into(),
        about: about.into(),
        button: button.to_owned(),
        broken: false,
    }
}

/// Nom d'une application, même illisible.
fn name(status: &Status) -> String {
    let known = status.manifest.as_ref().map(|found| found.name.clone());
    known.unwrap_or_else(|| status.id.clone())
}

/// Vrai si `llm` attend encore qu'on le choisisse, ou sa clé.
pub(crate) fn is_unset(llm: &Llm, os: bool) -> bool {
    let online = llm.url.starts_with("https://") || llm.url.is_empty();
    // Sur un ordinateur, l'adresse de départ est souvent la bonne.
    os && *llm == Llm::default()
        || llm.model.is_empty()
        || online && llm.api_key == Secret::default()
}

/// Ce qui manque à l'appareil, pour qui le règle.
fn device(control: &Control, config: &Config) -> Vec<Todo> {
    let mut all = Vec::new();
    let os = system::mode() == albertos_admin::device::Mode::Os;
    let household = control.household();
    let me = household.find(control.who().id());
    if household.is_empty() {
        all.push(todo(
            "profils",
            "",
            tr!("Crée ton profil"),
            tr!("Tes rappels, tes rendez-vous et tes conversations ne seront qu’à toi."),
            tr!("Créer"),
        ));
    } else if me.as_ref().is_some_and(|me| me.admin && !me.password) {
        all.push(todo(
            "profils",
            me.map_or(String::new(), |me| me.id).as_str(),
            tr!("Choisis ton mot de passe d’administration"),
            tr!("Pour régler l’appareil depuis un ordinateur ou un téléphone."),
            tr!("Choisir"),
        ));
    }
    if is_unset(&config.llm, os) {
        all.push(todo(
            "modele",
            "",
            tr!("Donne une intelligence à Albert"),
            tr!("Sans elle, il ne peut pas répondre."),
            tr!("Choisir"),
        ));
    }
    let silent = |local: &str, server: &str| local.is_empty() && server.is_empty();
    if silent(&config.local.speech, &config.stt.address)
        && silent(&config.local.voice, &config.tts.address)
    {
        all.push(todo(
            "voix",
            "",
            tr!("Fais parler Albert"),
            tr!("Un seul choix suffit pour l’écoute, la parole et le réveil."),
            tr!("Choisir"),
        ));
    }
    if config.position.is_none() {
        all.push(todo(
            "position",
            "",
            tr!("Dis où est la maison"),
            tr!("Pour la météo et les trajets. Tu choisis ce que chaque application en reçoit."),
            tr!("Indiquer"),
        ));
    }
    let found = update::status(&Helper::default());
    if found.step == Step::Available {
        all.push(todo(
            "mises-a-jour",
            "",
            tr!("Une nouvelle version d’AlbertOS est prête"),
            tr!("Version {version}", version = found.version),
            tr!("Voir"),
        ));
    }
    all
}

/// Ce que demandent les applications que la personne règle.
fn applications(control: &Control, config: &Config) -> Vec<Todo> {
    let (who, all) = (control.who(), control.installed());
    let mut found = Vec::new();
    for status in &all {
        if !who.rules(owner_of(&status.id)) {
            continue;
        }
        let base = base_of(&status.id);
        let own = config.modules.get(&status.id);
        // Éteinte par la personne, elle n'attend rien.
        let off = own.is_some_and(|own| !own.enabled && !own.approved.is_empty());
        let title = name(status);
        match status.state {
            Condition::Failed => found.push(Todo {
                broken: true,
                ..todo(
                    "modules",
                    base,
                    tr!("{name} ne marche plus", name = title),
                    status.error.clone().unwrap_or_default(),
                    tr!("Réparer"),
                )
            }),
            Condition::Waiting if !off && owner_of(&status.id).is_empty() => found.push(todo(
                "modules",
                base,
                tr!("{name} attend ton accord", name = title),
                tr!("Lis ce qu’elle demande avant de la démarrer."),
                tr!("Lire"),
            )),
            // Autorisée, mais chacun a la sienne : il manque celle de la personne.
            Condition::PerPerson if who.id().is_empty() => found.push(todo(
                "profils",
                "",
                tr!("Crée ton profil pour te servir de {name}", name = title),
                tr!("Chacun a la sienne, avec ses réglages et ses données."),
                tr!("Créer"),
            )),
            Condition::PerPerson if !config.modules.contains_key(&copy_for(base, who.id())) => {
                found.push(todo(
                    "modules",
                    base,
                    tr!("Sers-toi de {name}", name = title),
                    tr!("Chacun a la sienne, avec ses réglages et ses données."),
                    tr!("Commencer"),
                ));
            }
            _ => {}
        }
    }
    found.extend(control.wanting().into_iter().map(|wanting| {
        todo(
            "identifiants",
            "",
            tr!("{name} attend un compte", name = wanting.source),
            wanting.need.service,
            tr!("Choisir"),
        )
    }));
    found
}

/// Tout ce qui attend la personne, les pannes d'abord.
pub(crate) fn list(control: &Control) -> Vec<Todo> {
    let (config, who) = (control.config(), control.who());
    let mut all = applications(control, &config);
    if who.is_admin() {
        all.splice(0..0, device(control, &config));
    }
    all.sort_by_key(|todo| !todo.broken);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_intelligence_sans_modele_ni_cle_reste_a_choisir() {
        assert!(is_unset(&Llm::default(), true));
        assert!(!is_unset(&Llm::default(), false));
        let mut llm = Llm {
            url: "https://openrouter.ai/api/v1".to_owned(),
            ..Llm::default()
        };
        assert!(is_unset(&llm, false), "sans clé");
        llm.api_key = Secret::new("k");
        assert!(!is_unset(&llm, true));
        llm.model.clear();
        assert!(is_unset(&llm, true), "sans modèle");
    }
}
