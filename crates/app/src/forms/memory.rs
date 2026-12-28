//! Page Mémoire : ce que l'assistant retient pour la personne, et pour toute la maison.

use albertos_admin::Backend;
use albertos_core::config::Config;
use albertos_core::memory::{Edit, Fact, MOST};
use albertos_i18n::tr;

use super::{Context, Group, Input, Row, Tone, enter, inside};
use crate::control::Control;

/// Chemin d'une phrase de plus ; aucun numéro n'a ce nom.
const NEW: &str = "new";
const HOME: &str = "home";
const MINE: &str = "mine";

fn change(context: &Context, home: bool, edit: Edit) -> bool {
    let done = context.control.edit_memory(home, edit);
    let good = done.is_ok();
    context.report(done);
    good
}

fn path(home: bool, id: &impl ToString) -> Vec<String> {
    vec![if home { HOME } else { MINE }.to_owned(), id.to_string()]
}

/// Une phrase : la corriger, ou l'effacer.
fn line(home: bool, fact: &Fact) -> Row {
    let id = fact.id;
    Row::button(fact.text.as_str(), tr!("Effacer"), |_| {})
        .also(tr!("Modifier"))
        .danger(tr!("Oublier « {fact} » ?", fact = fact.text))
        .act(move |context, input| {
            if let Input::Number(2) = input {
                enter(context, path(home, &id));
            } else {
                change(context, home, Edit::Remove { id });
            }
        })
}

fn facts(home: bool, title: &str, about: &str, facts: &[Fact], rules: bool) -> Group {
    let mut rows: Vec<Row> = if rules {
        facts.iter().map(|fact| line(home, fact)).collect()
    } else {
        let texts = facts.iter().map(|fact| fact.text.as_str());
        texts.map(|text| Row::note(text, Tone::Neutral)).collect()
    };
    if rows.is_empty() {
        rows.push(Row::note(tr!("Rien pour l’instant."), Tone::Neutral));
    }
    if rules && facts.len() < MOST {
        rows.push(Row::button("", tr!("Ajouter"), move |context| {
            enter(context, path(home, &NEW));
        }));
    }
    if rules && facts.len() > 1 {
        rows.push(
            Row::button(tr!("Tout oublier"), tr!("Tout effacer"), move |context| {
                change(context, home, Edit::Clear);
            })
            .danger(tr!("Tout effacer ? Impossible de revenir en arrière.")),
        );
    }
    Group::new(title, rows).about(about)
}

/// La phrase ouverte, à écrire ou à corriger.
fn writing(home: bool, fact: Option<&Fact>) -> (Vec<Group>, String) {
    let id = fact.map(|fact| fact.id);
    let title = if id.is_some() {
        tr!("Modifier")
    } else {
        tr!("Ajouter")
    };
    let text = fact.map_or("", |fact| fact.text.as_str());
    let row = Row::text(tr!("À retenir"), text, |_, _| {})
        .example(tr!("Les poubelles passent le mardi"))
        .act(move |context, input| {
            let Input::Text(text) = input else { return };
            let edit = match id {
                Some(id) => Edit::Change { id, text },
                None => Edit::Add { text },
            };
            if change(context, home, edit) {
                enter(context, Vec::new());
            }
        });
    let about = if home {
        tr!("Tout le monde pourra l’entendre, même sans ouvrir de profil.")
    } else {
        tr!("Personne d’autre ne pourra l’entendre.")
    };
    let groups = vec![Group::new(title, vec![row]).about(about)];
    (groups, title.to_owned())
}

/// Page Mémoire, ou la phrase qui y est ouverte.
pub(super) fn page(control: &Control, config: &Config) -> (Vec<Group>, String) {
    let known = match control.memory() {
        Ok(known) => known,
        Err(error) => {
            let row = Row::note(error.message(), Tone::Danger);
            return (vec![Group::new("", vec![row])], String::new());
        }
    };
    let inside = inside();
    if let [scope, id] = inside.as_slice() {
        let home = scope == HOME;
        let all = if home {
            Some(&known.home)
        } else {
            known.mine.as_ref()
        };
        let mut all = all.into_iter().flatten();
        let fact = all.find(|fact| fact.id.to_string() == *id);
        if fact.is_some() || id == NEW {
            return writing(home, fact);
        }
    }
    let mut groups = vec![Group::new(
        "",
        vec![Row::note(
            tr!(
                "Dis « retiens que… » ou « oublie que… ». Albert relit ces phrases à chaque demande : elles partent donc vers le modèle choisi, en ligne ou non."
            ),
            Tone::Neutral,
        )],
    )];
    if let Some(mine) = &known.mine {
        let about = tr!("Personne d’autre ne la voit, pas même un administrateur.");
        groups.push(facts(false, tr!("Ta mémoire"), about, mine, true));
    }
    let about = tr!("Tout le monde peut l’entendre, même sans ouvrir de profil.");
    groups.push(facts(
        true,
        tr!("Mémoire de la maison"),
        about,
        &known.home,
        known.rules,
    ));
    if known.rules && known.mine.is_some() {
        let row = Row::toggle(
            tr!("Sans profil ouvert, retenir pour la maison"),
            config.profiles.guest_memory,
            |config, on| config.profiles.guest_memory = on,
        );
        groups.push(Group::new(
            tr!("Invités"),
            vec![row.hint(tr!(
                "Éteint, Albert propose d’ouvrir un profil. Un invité ne peut jamais corriger ni effacer."
            ))],
        ));
    }
    (groups, String::new())
}
