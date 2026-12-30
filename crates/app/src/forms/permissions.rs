//! Page Permissions, et les mêmes lignes sur la page d'un module.

use std::rc::Rc;

use albertos_admin::Backend;
use albertos_core::config::{Config, Consent, Module, Position};
use albertos_core::people::owner_of;
use albertos_host::{Level, Permission, Status, Wish};
use albertos_i18n::tr;

use super::modules::{allowed, own};
use super::{Group, Row, when};
use crate::control::Control;

/// Réponse montrée : celle de la personne, ou celle qui vaut sans réponse.
fn shown(wish: &Wish, settings: &Module) -> Option<Consent> {
    match wish.consent(settings) {
        Some(Consent::Granted | Consent::City) if wish.level == Level::Approximate => {
            Some(Consent::Approximate)
        }
        Some(Consent::Granted) if wish.level == Level::City => Some(Consent::City),
        consent => consent,
    }
}

/// Ligne d'une permission : à qui, ou laquelle, puis de quoi répondre.
fn line(
    (label, about): (&str, &str),
    status: &Status,
    wish: &Wish,
    settings: &Module,
    home: Option<&Position>,
) -> Row {
    let mut notes = Vec::new();
    if !wish.why.is_empty() {
        notes.push(wish.why.clone());
    }
    if !about.is_empty() {
        notes.push(about.to_owned());
    }
    let consent = shown(wish, settings);
    if consent.is_none() {
        notes.push(tr!("Pas encore décidé : il te la demandera au premier besoin.").to_owned());
    } else if !wish.optional {
        notes.push(tr!("Sans elle, l’application s’arrête.").to_owned());
    }
    if let Some(time) = status.uses.get(&wish.name) {
        notes.push(tr!("Dernier usage : {time}", time = when(*time)));
    }
    // Ce qu'il reçoit vraiment, et non un mot à interpréter.
    let level = match consent {
        Some(Consent::Approximate) => Some(Level::Approximate),
        Some(Consent::City) => Some(Level::City),
        Some(Consent::Granted) => Some(Level::Exact),
        _ => None,
    };
    if wish.name == Permission::Location
        && let (Some(level), Some(home)) = (level, home)
    {
        notes.push(tr!("Il reçoit : {place}", place = home.at(level).line()));
    }
    let (id, name) = (status.id.clone(), wish.name.name().to_owned());
    let put = move |config: &mut Config, consent: Consent| {
        own(config, &id).permissions.insert(name.clone(), consent);
    };
    let row = if wish.name == Permission::Location {
        let mut choices = vec![
            (Consent::Denied, tr!("Non")),
            (Consent::Approximate, tr!("À 10 km près")),
        ];
        if wish.level >= Level::City {
            choices.push((Consent::City, tr!("Ville")));
        }
        if wish.level == Level::Exact {
            choices.push((Consent::Granted, tr!("Exacte")));
        }
        let current = consent.and_then(|own| choices.iter().position(|(one, _)| *one == own));
        let names = choices.iter().map(|(_, name)| (*name).to_owned()).collect();
        Row::choice(label, names, current, move |config, index| {
            if let Some((consent, _)) = choices.get(index) {
                put(config, *consent);
            }
        })
    } else {
        let on = consent.is_some_and(|consent| consent != Consent::Denied);
        Row::toggle(label, on, move |config, on| {
            put(
                config,
                if on {
                    Consent::Granted
                } else {
                    Consent::Denied
                },
            );
        })
    };
    row.hint(notes.join("\n")).guarded(&status.identity)
}

/// Permissions d'un module autorisé.
pub(super) fn of_module(status: &Status, settings: &Module, config: &Config) -> Option<Group> {
    let home = config.position.as_ref();
    let wishes = &status.manifest.as_ref()?.permissions;
    let rows: Vec<Row> = wishes
        .iter()
        .map(|wish| {
            let texts = (wish.name.title(), wish.name.about());
            line(texts, status, wish, settings, home)
        })
        .collect();
    (!rows.is_empty()).then(|| {
        Group::new(tr!("Permissions"), rows).about(tr!(
            "Ce qu’il peut faire. Tu peux changer d’avis à tout moment."
        ))
    })
}

/// Page Permissions : chacune, et les modules qui la demandent.
pub(super) fn page(control: &Control, config: &Config) -> Vec<Group> {
    let (all, who) = (control.installed(), control.who());
    let running: Vec<(&Status, &Module)> = all
        .iter()
        .filter(|status| allowed(status, config) && who.rules(owner_of(&status.id)))
        .filter_map(|status| Some((status, config.modules.get(&status.id)?)))
        .collect();
    let running = Rc::new(running);
    let groups = Permission::ALL.into_iter().filter_map(|permission| {
        let rows: Vec<Row> = running
            .iter()
            .filter_map(|(status, settings)| {
                let manifest = status.manifest.as_ref()?;
                let wish = manifest.wish(permission)?;
                let texts = (manifest.name.as_str(), "");
                Some(line(
                    texts,
                    status,
                    wish,
                    settings,
                    config.position.as_ref(),
                ))
            })
            .collect();
        (!rows.is_empty()).then(|| Group::new(permission.title(), rows).about(permission.about()))
    });
    let groups: Vec<Group> = groups.collect();
    if groups.is_empty() {
        let none = tr!("Aucune application autorisée pour l’instant.");
        return vec![Group::new(
            tr!("Permissions"),
            vec![Row::note(none, super::Tone::Neutral)],
        )];
    }
    groups
}
