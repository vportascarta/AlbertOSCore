//! Pages Modules et Magasin.

use std::cell::RefCell;
use std::rc::Rc;

use albertos_admin::Backend;
use albertos_admin::store::Offered;
use albertos_core::config::{Config, Module, Secret, ToolMode};
use albertos_core::database::fold;
use albertos_core::people::{base_of, copy_for, owner_of};
use albertos_core::reach::{allows, withdraw};
use albertos_host::{
    Category, Permission, Setting, SettingKind, State as Condition, Status, Support, Tool,
};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, ModulePick, Section, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{
    Context, Group, Input, Nature, Row, Tone, device, enter, inside, lists, permissions, rank,
    save, tone,
};
use crate::control::Control;
use crate::shelf::{self, Shelf};
use crate::view::glyph;

/// Nom d'un module, même si l'appareil ne sait pas le lire.
fn name(status: &Status, shelf: &Shelf) -> String {
    let own = status.manifest.as_ref().map(|found| found.name.clone());
    own.or_else(|| {
        let known = shelf
            .offers
            .iter()
            .find(|offer| offer.id == status.identity);
        known.map(|offer| offer.name.clone())
    })
    .unwrap_or_else(|| status.id.clone())
}

/// Icône d'un module, sinon celle de tous.
fn icon(status: &Status) -> String {
    let own = status.manifest.as_ref().map(|found| found.icon.clone());
    known_icon(&own.unwrap_or_default())
}

fn known_icon(name: &str) -> String {
    let found = albertos_core::icon::find(name).map(|_| name);
    found.unwrap_or("puzzle").to_owned()
}

/// Vrai si la personne a autorisé ce fichier-là.
pub(super) fn allowed(status: &Status, config: &Config) -> bool {
    let on = |id: &str| config.modules.get(id).filter(|own| own.enabled);
    // L'accord est donné une fois, pour tous les exemplaires.
    let agreed = on(base_of(&status.id)).is_some_and(|own| own.approved == status.digest);
    agreed && on(&status.id).is_some()
}

fn condition(status: &Status, config: &Config) -> (&'static str, Tone) {
    match status.state {
        Condition::Loading => (tr!("Lecture en cours"), Tone::Neutral),
        Condition::Running => (tr!("En marche"), Tone::Good),
        Condition::Failed => (tr!("En panne"), Tone::Danger),
        Condition::PerPerson => (tr!("Une pour chacun"), Tone::Neutral),
        Condition::Waiting => match config.modules.get(&status.id) {
            Some(own)
                if !own.enabled
                    && (!own.approved.is_empty() || !owner_of(&status.id).is_empty()) =>
            {
                (tr!("Éteinte"), Tone::Neutral)
            }
            _ => (tr!("À autoriser"), Tone::Warning),
        },
    }
}

/// Application telle que la personne la voit : une seule, même si elle a son propre exemplaire.
struct Entry {
    base: Status,
    /// L'exemplaire de la personne, s'il y en a un.
    mine: Option<Status>,
}

impl Entry {
    /// Exemplaire dont l'état et les réglages comptent pour la personne.
    fn shown(&self) -> &Status {
        self.mine.as_ref().unwrap_or(&self.base)
    }

    fn state(&self, config: &Config) -> (&'static str, Tone) {
        // Tant qu'elle attend un accord, celle de la personne ne peut pas marcher.
        if self.base.state == Condition::PerPerson {
            condition(self.shown(), config)
        } else {
            condition(&self.base, config)
        }
    }
}

/// Applications de la page.
fn entries(control: &Control) -> Vec<Entry> {
    let (all, who) = (control.installed(), control.who());
    let bases = all.iter().filter(|status| owner_of(&status.id).is_empty());
    let found = bases.map(|base| {
        let copy = copy_for(&base.id, who.id());
        let mine = all
            .iter()
            .find(|one| !who.id().is_empty() && one.id == copy);
        Entry {
            base: base.clone(),
            mine: mine.cloned(),
        }
    });
    found.collect()
}

/// Ouvre le module de ce rang.
pub(super) fn pick(context: &Context, index: usize) {
    if let Some(entry) = entries(&context.control).into_iter().nth(index) {
        enter(context, vec![entry.base.id]);
    }
}

/// Page des applications : la liste, et celle qui est ouverte. Sans choix, la première.
pub(super) fn modules(
    window: &MainWindow,
    control: &Control,
    config: &Config,
) -> (Vec<Group>, String) {
    let (all, shelf, path) = (entries(control), shelf::look(), inside());
    let opened = path.first();
    let index = opened.and_then(|id| all.iter().position(|one| one.base.id == base_of(id)));
    let picks = all.iter().map(|entry| {
        let (state, color) = entry.state(config);
        let next = shelf::next(&entry.base, &shelf.offers);
        ModulePick {
            id: entry.base.id.as_str().into(),
            name: name(&entry.base, &shelf).into(),
            glyph: glyph(&icon(&entry.base)),
            about: next
                .map_or_else(String::new, |next| {
                    tr!("Version {version} disponible", version = next.version)
                })
                .into(),
            status: state.into(),
            tone: tone(color),
        }
    });
    let state = window.global::<State>();
    let picks: Vec<ModulePick> = picks.collect();
    if picks != slint::Model::iter(&state.get_modules()).collect::<Vec<_>>() {
        state.set_modules(ModelRc::from(Rc::new(VecModel::from(picks))));
    }
    let Some(entry) = all.get(index.unwrap_or(0)) else {
        state.set_module_current(-1);
        return (Vec::new(), String::new());
    };
    state.set_module_current(i32::try_from(index.unwrap_or(0)).unwrap_or(-1));
    let title = index.map_or_else(String::new, |_| name(&entry.base, &shelf));
    if let Some(found) = list_form(control, entry, &path) {
        return (found, title);
    }
    (detail(control, entry, &shelf, config), title)
}

/// Élément de liste ouvert dans la page, s'il y en a un.
fn list_form(control: &Control, entry: &Entry, path: &[String]) -> Option<Vec<Group>> {
    let [id, list, item @ ..] = path else {
        return None;
    };
    let mut both = [Some(&entry.base), entry.mine.as_ref()].into_iter();
    let status = both.find_map(|one| one.filter(|status| status.id == *id))?;
    lists::form(control, status, list, item.first())
}

/// Réglages d'un module dans `config`.
pub(super) fn own<'a>(config: &'a mut Config, id: &str) -> &'a mut Module {
    config.modules.entry(id.to_owned()).or_default()
}

/// Page d'une application : d'abord ce qui sert, puis « Avancé ».
fn detail(control: &Control, entry: &Entry, shelf: &Shelf, config: &Config) -> Vec<Group> {
    if !control.who().is_admin() {
        return own_page(control, entry, shelf, config);
    }
    let status = &entry.base;
    let id = status.id.clone();
    let settings = config.modules.get(&id).cloned().unwrap_or_default();
    let readable = status
        .contract
        .as_ref()
        .is_none_or(|contract| contract.support == Support::Supported);
    let (head, removal) = (
        head(entry, shelf, config, readable),
        removal(status, &name(status, shelf)),
    );
    let Some(manifest) = status.manifest.as_ref().filter(|_| readable) else {
        return vec![head, removal, technical(status)];
    };
    if !allowed(status, config) {
        return vec![
            agreement(status, manifest, &settings),
            head,
            removal,
            technical(status),
        ];
    }
    let mut groups = vec![head];
    let shown = entry.shown();
    let own = config.modules.get(&shown.id).cloned().unwrap_or_default();
    // Une application propre à chacun n'a rien à régler pour la maison.
    let useful = manifest.serves_house() || entry.mine.is_some();
    if useful {
        groups.extend(chosen(control, shown, &own));
    }
    groups.extend(sharing(control, status, &settings));
    if useful {
        groups.extend(permissions::of_module(shown, &own, config));
    }
    groups.extend(lent(control, &shown.id));
    groups.push(removal);
    if useful {
        groups.extend(tools(shown, &own));
    }
    groups.push(hosts(&id, manifest, &settings).advanced());
    groups.extend(duration(&id, manifest, &settings).map(Group::advanced));
    if manifest.keeps() && useful {
        groups.push(storage(&shown.id, shown.used, &own).advanced());
    }
    groups.push(technical(status));
    groups
}

/// Haut de la page : son état, ce qui ne va pas, et de quoi l'éteindre.
fn head(entry: &Entry, shelf: &Shelf, config: &Config, readable: bool) -> Group {
    let status = &entry.base;
    let (state, color) = entry.state(config);
    let mut rows = vec![Row::state(tr!("État"), state, color)];
    if !readable && let Some(contract) = &status.contract {
        rows.push(Row::note(shelf::described(contract), Tone::Danger));
    }
    // Le contrat dit déjà pourquoi un module non pris en charge ne marche pas.
    if readable {
        rows.extend(trouble(entry.shown()));
    }
    rows.extend(renewal(status, shelf));
    let on = allowed(status, config);
    if on && let Some(manifest) = &status.manifest {
        if manifest.serves_house() {
            let module = status.id.clone();
            rows.push(
                Row::toggle(
                    tr!("Se servir de cette application"),
                    true,
                    move |config, on| {
                        own(config, &module).enabled = on;
                    },
                )
                .hint(tr!(
                    "Éteinte, elle ne fait plus rien, et garde ses réglages."
                )),
            );
        }
        if !manifest.channels.is_empty() {
            rows.push(
                Row::open(tr!("Régler ses notifications"), |context| {
                    show(context, Section::Notices);
                })
                .hint(tr!("Affichées, silencieuses, analysées ou ignorées.")),
            );
        }
    }
    let about = status.manifest.as_ref();
    let about = about.map_or("", |found| found.description.as_str());
    Group::new(name(status, shelf), rows).about(about)
}

/// La panne, et le bouton qui relance.
fn trouble(status: &Status) -> Vec<Row> {
    let Some(error) = &status.error else {
        return Vec::new();
    };
    let id = status.id.clone();
    let again = Row::button(
        tr!("Vérifie ses réglages, puis relance-la."),
        tr!("Relancer"),
        move |context| {
            let result = context.control.restart(&id);
            context.report(result);
        },
    );
    vec![Row::note(error.as_str(), Tone::Danger), again.main()]
}

/// La version plus récente du magasin, et le bouton qui la télécharge.
fn renewal(status: &Status, shelf: &Shelf) -> Option<Row> {
    let next = shelf::next(status, &shelf.offers)?;
    let store = next.id.clone();
    let busy = shelf.busy.contains(&next.id);
    let signed = if next.signed {
        tr!("Signée par AlbertOS.")
    } else {
        tr!("Non signée : installe-la seulement si tu connais son auteur.")
    };
    let notes = shelf::lines(&next.notes);
    let button = if busy {
        tr!("Téléchargement…")
    } else {
        tr!("Mettre à jour")
    };
    let row = Row::button(
        tr!("Version {version} disponible", version = next.version),
        button,
        move |context| {
            shelf::fetch(&context.control, store.clone(), false);
            context.redraw();
        },
    );
    let row = row.hint(format!("{signed}\n{notes}").trim_end()).main();
    Some(row.busy(busy).guarded(&status.identity))
}

/// Ce que demande une application, et le bouton qui l'accepte.
fn agreement(status: &Status, manifest: &albertos_host::Manifest, settings: &Module) -> Group {
    let changed = !shelf::asked(status, Some(settings)).is_empty();
    let (module, digest) = (status.id.clone(), status.digest.clone());
    let button = if changed {
        tr!("Accepter cette version")
    } else {
        tr!("Autoriser")
    };
    let rows = vec![
        Row::note(shelf::asks(manifest, settings), Tone::Neutral),
        Row::button("", button, move |context| {
            let result = context.control.agree(&module, &digest);
            context.report(result);
        })
        .main()
        .guarded(&status.identity),
    ];
    let title = if changed {
        tr!("Une nouvelle version attend ton accord")
    } else {
        tr!("Cette application demande")
    };
    Group::new(title, rows)
}

fn removal(status: &Status, title: &str) -> Group {
    let module = status.id.clone();
    let row = Row::button(
        tr!("Retirer cette application"),
        tr!("Retirer"),
        move |context| {
            let result = context.control.uninstall(&module);
            if result.is_ok() {
                enter(context, Vec::new());
            }
            context.report(result);
        },
    )
    .hint(tr!(
        "Partent avec elle : ses réglages, ses données et ses fichiers, ses permissions, ses favoris et ses widgets. Un compte dont elle seule se sert aussi."
    ))
    .danger(tr!(
        "Retirer {name} ? Impossible de revenir en arrière.",
        name = title
    ))
    .guarded(&status.identity);
    Group::new("", vec![row])
}

/// Ce qui ne sert qu'à comprendre une panne.
fn technical(status: &Status) -> Group {
    let version = status.manifest.as_ref().map_or("", |found| &found.version);
    let version = if version.is_empty() {
        tr!("Version inconnue")
    } else {
        version
    };
    let mut rows = vec![Row::value(tr!("Version"), version).hint(status.identity.as_str())];
    if let Some(contract) = &status.contract {
        rows.push(Row::note(shelf::described(contract), Tone::Neutral));
    }
    let source = status.id.clone();
    rows.push(
        Row::open(tr!("Ses échanges"), move |context| {
            device::follow(&source);
            show(context, Section::Journal);
        })
        .hint(tr!("Ce qu’elle envoie et reçoit.")),
    );
    Group::new(tr!("Détails"), rows).advanced()
}

/// Réglages et listes d'un exemplaire.
fn chosen(control: &Control, status: &Status, settings: &Module) -> Vec<Group> {
    let (id, mut groups) = (status.id.clone(), Vec::new());
    let Some(manifest) = &status.manifest else {
        return groups;
    };
    let tool_named = |tool: &str| manifest.tools.iter().any(|known| known.name == tool);
    let mine: Vec<Row> = manifest
        .settings
        .iter()
        .filter(|setting| !tool_named(&setting.tool))
        .map(|item| setting(&id, item, settings, &manifest.settings))
        .collect();
    if !mine.is_empty() {
        groups.push(Group::new(tr!("Réglages"), mine));
    }
    // Une liste se règle dans un module en marche, et s'enregistre d'elle-même.
    if status.state == Condition::Running {
        for list in &manifest.lists {
            groups.push(lists::items(control, &id, list));
        }
    }
    groups
}

/// Quand l'assistant se sert de chaque outil, avec les réglages propres à un outil.
fn tools(status: &Status, settings: &Module) -> Option<Group> {
    let (id, manifest) = (&status.id, status.manifest.as_ref()?);
    (!manifest.tools.is_empty()).then(|| {
        let rows = manifest.tools.iter().flat_map(|item| {
            let mode = settings.tools.get(&item.name).copied().unwrap_or(item.mode);
            let own = manifest
                .settings
                .iter()
                .filter(|setting| mode != ToolMode::Off && setting.tool == item.name);
            let mut rows = vec![tool(id, item, mode)];
            rows.extend(own.map(|item| setting(id, item, settings, &manifest.settings)));
            rows
        });
        Group::new(tr!("Outils"), rows.collect())
            .about(tr!("Quand Albert s’en sert."))
            .advanced()
    })
}

/// Page d'une application pour qui ne règle que la sienne.
fn own_page(control: &Control, entry: &Entry, shelf: &Shelf, config: &Config) -> Vec<Group> {
    let status = entry.shown();
    let (state, color) = entry.state(config);
    let Some(manifest) = &status.manifest else {
        return Vec::new();
    };
    let on = entry.mine.is_some() && allowed(status, config);
    let mut head = vec![Row::state(tr!("État"), state, color)];
    if manifest.serves_each() {
        if on {
            head.extend(trouble(status));
        }
        head.push(take(&entry.base, on));
    } else {
        head.push(Row::note(
            tr!("Elle sert à toute la maison : un administrateur la règle."),
            Tone::Neutral,
        ));
    }
    let head = Group::new(name(status, shelf), head).about(manifest.description.as_str());
    let mut groups = vec![head];
    if on {
        let id = &status.id;
        let settings = config.modules.get(id).cloned().unwrap_or_default();
        groups.extend(chosen(control, status, &settings));
        groups.extend(permissions::of_module(status, &settings, config));
        groups.extend(lent(control, id));
        groups.extend(tools(status, &settings));
        if manifest.keeps() {
            groups.push(storage(id, status.used, &settings).advanced());
        }
    }
    groups
}

/// Avoir son propre exemplaire, ou l'éteindre.
fn take(status: &Status, on: bool) -> Row {
    let base = base_of(&status.id).to_owned();
    Row::toggle(tr!("M’en servir"), on, |_, _| {})
        .act(move |context, input| {
            let on = matches!(input, Input::Number(1));
            let result = context.control.take_module(&base, on);
            context.report(result);
        })
        .hint(tr!(
            "Tu as la tienne, avec tes réglages, tes comptes et tes données. Personne d’autre ne les voit."
        ))
}

/// Qui peut se servir d'un module de la maison. Rien tant qu'aucun profil n'existe.
fn sharing(control: &Control, status: &Status, settings: &Module) -> Option<Group> {
    let manifest = status.manifest.as_ref()?;
    let people = control.household().list();
    if people.is_empty() {
        // Propre à chacun, elle ne sert à personne tant qu'il n'y a pas de profil.
        return (!manifest.serves_house()).then(|| {
            let row = Row::button(
                tr!("Chacun a la sienne : crée d’abord ton profil."),
                tr!("Créer mon profil"),
                |context| show(context, Section::Profiles),
            );
            Group::new(tr!("Qui s’en sert"), vec![row.main()])
        });
    }
    let id = status.id.clone();
    let mut rows = Vec::new();
    if manifest.serves_each() && !control.who().id().is_empty() {
        let mine = copy_for(&id, control.who().id());
        let taken = control.config();
        let taken = taken.modules.get(&mine).is_some_and(|own| own.enabled);
        rows.push(take(status, taken));
    }
    if manifest.serves_house() {
        let open = settings.guest != Some(false);
        let module = id.clone();
        let row = Row::toggle(tr!("Utilisable sans profil"), open, move |config, on| {
            own(config, &module).guest = Some(on);
        })
        .hint(tr!(
            "Par n’importe qui devant l’écran : ses outils, ses widgets, ses boutons et ses notifications."
        ));
        rows.push(if settings.guest.is_none() {
            // D'avant les profils : personne ne l'a encore décidé.
            row.status(tr!("À revoir"), Tone::Warning)
        } else {
            row
        });
        if settings.guest.is_none() {
            let module = id.clone();
            rows.push(Row::button(
                tr!("Installée avant les profils, elle est restée ouverte à tous."),
                tr!("La laisser ouverte"),
                move |context| {
                    let module = module.clone();
                    save(
                        context,
                        Rc::new(move |config| own(config, &module).guest = Some(true)),
                    );
                },
            ));
        }
        if settings.guest == Some(true) {
            rows.extend(manifest.tools.iter().map(|tool| {
                let open = settings.guest_tools.get(&tool.name).copied();
                let title = if tool.title.is_empty() {
                    &tool.name
                } else {
                    &tool.title
                };
                let (module, key) = (id.clone(), tool.name.clone());
                let row = Row::toggle(
                    tr!("Sans profil : {tool}", tool = title),
                    open.unwrap_or(!tool.private),
                    move |config, on| {
                        own(config, &module).guest_tools.insert(key.clone(), on);
                    },
                );
                if tool.private {
                    row.hint(tr!("L’application le déconseille."))
                } else {
                    row
                }
            }));
        }
    }
    let members: Vec<_> = people.iter().filter(|person| !person.admin).collect();
    let everyone: std::collections::BTreeSet<String> =
        members.iter().map(|person| person.id.clone()).collect();
    for person in members {
        let on = settings.members.as_ref();
        let on = on.is_none_or(|members| members.contains(&person.id));
        let (module, person_id, everyone) = (id.clone(), person.id.clone(), everyone.clone());
        rows.push(Row::toggle(person.name.as_str(), on, move |config, on| {
            let members = &mut own(config, &module).members;
            let mut chosen = members.clone().unwrap_or_else(|| everyone.clone());
            if on {
                chosen.insert(person_id.clone());
            } else {
                chosen.remove(&person_id);
            }
            // Permis à tous, il l'est aussi à qui arrivera plus tard.
            *members = (!chosen.is_superset(&everyone)).then_some(chosen);
        }));
    }
    (!rows.is_empty()).then(|| {
        Group::new(tr!("Qui s’en sert"), rows).about(tr!(
            "Chacun, ou seulement qui tu choisis. Un administrateur peut toujours s’en servir."
        ))
    })
}

const MODES: [ToolMode; 3] = [ToolMode::Free, ToolMode::Ask, ToolMode::Off];

fn tool(id: &str, item: &Tool, mode: ToolMode) -> Row {
    let (id, tool) = (id.to_owned(), item.name.clone());
    let title = if item.title.is_empty() {
        &item.name
    } else {
        &item.title
    };
    let names = [tr!("Libre"), tr!("Demander à l’écran"), tr!("Désactivé")];
    Row::choice(
        title.as_str(),
        names.map(ToOwned::to_owned).to_vec(),
        rank(&MODES, &mode),
        move |config, index| {
            let mode = MODES[index.min(MODES.len() - 1)];
            own(config, &id).tools.insert(tool.clone(), mode);
        },
    )
    .hint(item.description.as_str())
}

/// Réglage d'un module, selon sa nature. Changer une adresse efface ses secrets : ils ne
/// doivent pas partir ailleurs.
fn setting(id: &str, item: &Setting, settings: &Module, all: &[Setting]) -> Row {
    let kept = settings.settings.get(&item.key);
    let value = kept.map_or("", Secret::reveal);
    let (module, key) = (id.to_owned(), item.key.clone());
    let put = move |config: &mut Config, value: Secret| {
        own(config, &module).settings.insert(key.clone(), value);
    };
    let label = item.label.as_str();
    let row = match item.kind {
        SettingKind::Secret => Row::secret(label, &Secret::new(value), put),
        SettingKind::Choice => {
            let values: Vec<String> = item.options.iter().map(|one| one.value.clone()).collect();
            let names = item.options.iter().map(|one| one.label.clone()).collect();
            let chosen = if value.is_empty() {
                item.default.as_str()
            } else {
                value
            };
            let current = values.iter().position(|value| value == chosen);
            Row::choice(label, names, current, move |config, index| {
                if let Some(value) = values.get(index) {
                    put(config, Secret::new(value.as_str()));
                }
            })
        }
        SettingKind::Toggle => {
            let on = if value.is_empty() {
                item.default.as_str()
            } else {
                value
            };
            Row::toggle(label, on == "yes", move |config, on| {
                put(config, Secret::new(if on { "yes" } else { "no" }));
            })
        }
        SettingKind::Url => {
            let secrets: Vec<String> = all
                .iter()
                .filter(|other| other.kind == SettingKind::Secret)
                .map(|other| other.key.clone())
                .collect();
            let (module, before) = (id.to_owned(), value.to_owned());
            Row::text(label, value, move |config, text| {
                put(config, Secret::new(text));
                if text != before {
                    for secret in &secrets {
                        own(config, &module).settings.remove(secret);
                    }
                }
            })
            .hint(tr!(
                "L’application pourra joindre cette adresse. En changer efface le jeton enregistré."
            ))
            .example(item.default.as_str())
            .typed(Nature::Address)
            .find(&item.find)
        }
        SettingKind::Text
        | SettingKind::Email
        | SettingKind::Number
        | SettingKind::Time
        | SettingKind::Date => Row::text(label, value, move |config, text| {
            put(config, Secret::new(text));
        })
        .typed(match item.kind {
            SettingKind::Email => Nature::Address,
            SettingKind::Number => Nature::Number(item.digits),
            SettingKind::Time => Nature::Time,
            SettingKind::Date => Nature::Date,
            _ => Nature::Text,
        })
        .example(item.default.as_str()),
    };
    if item.hint.is_empty() {
        row
    } else {
        row.hint(item.hint.as_str())
    }
}

/// Adresses demandées, un interrupteur chacune, puis celles ajoutées à la main.
fn hosts(id: &str, manifest: &albertos_host::Manifest, settings: &Module) -> Group {
    let known: Vec<String> = manifest
        .hosts
        .iter()
        .map(|host| host.host.clone())
        .collect();
    let mut rows: Vec<Row> = manifest
        .hosts
        .iter()
        .map(|access| {
            let (module, host) = (id.to_owned(), access.host.clone());
            let on = allows(&settings.hosts, &host);
            let why = if access.why.is_empty() {
                tr!("L’application ne dit pas à quoi sert cette adresse.").to_owned()
            } else {
                access.why.clone()
            };
            let hint = [shelf::warning(access), Some(why)];
            Row::toggle(shelf::place(access), on, move |config, on| {
                let hosts = &mut own(config, &module).hosts;
                withdraw(hosts, &host);
                if on {
                    hosts.push(host.clone());
                }
            })
            .hint(hint.into_iter().flatten().collect::<Vec<_>>().join("\n"))
        })
        .collect();
    let module = id.to_owned();
    // Une adresse permise autrefois en entier n'est pas un ajout de la personne.
    let mut known = known;
    let whole = known.iter().map(|host| host.split(' ').next());
    let whole: Vec<String> = whole.flatten().map(ToOwned::to_owned).collect();
    known.extend(whole);
    let more = settings.hosts.iter().filter(|host| !known.contains(host));
    let more: Vec<&str> = more.map(String::as_str).collect();
    let about = if known.is_empty() {
        tr!("Cette application ne demande aucune adresse fixe.")
    } else {
        tr!("Tout le reste est bloqué.")
    };
    rows.push(
        Row::text(
            tr!("Autres hôtes permis"),
            more.join(", "),
            move |config, text| {
                let hosts = &mut own(config, &module).hosts;
                hosts.retain(|host| known.contains(host));
                let new = text.split(',').map(str::trim);
                hosts.extend(new.filter(|host| !host.is_empty()).map(ToOwned::to_owned));
            },
        )
        .hint(tr!("Séparés par des virgules."))
        .typed(Nature::Address)
        .example("api.exemple.ca, serveur:8123"),
    );
    Group::new(tr!("Adresses permises"), rows).about(about)
}

fn storage(id: &str, used: u64, settings: &Module) -> Group {
    let module = id.to_owned();
    let mut rows = vec![
        Row::text(
            tr!("Place accordée, en Mo"),
            settings.storage.to_string(),
            move |config, text| {
                let own = own(config, &module);
                own.storage = text
                    .parse()
                    .map_or(own.storage, |size: u32| size.clamp(1, 1_000));
            },
        )
        .typed(Nature::COUNT)
        .hint(tr!("De 1 à 1000.")),
    ];
    let tenths = used / 100_000;
    let spent = albertos_i18n::decimal(&format!("{}.{}", tenths / 10, tenths % 10));
    if used == 0 {
        rows.push(Row::value(
            tr!("Place prise"),
            tr!("Rien de gardé pour l’instant."),
        ));
    } else {
        let module = id.to_owned();
        rows.push(
            Row::button(
                tr!("Place prise"),
                tr!("Effacer ses données"),
                move |context| context.report(context.control.erase(&module)),
            )
            .hint(tr!(
                "{spent} Mo. Seule cette application lit ces données.",
                spent
            ))
            .danger(tr!(
                "Effacer ces données ? Impossible de revenir en arrière."
            )),
        );
    }
    Group::new(tr!("Données"), rows)
}

/// Ce que le magasin dit de plus d'un module : ses images, puis ses dernières versions.
fn presented(control: &Control, offer: &Offered) -> Vec<Group> {
    let mut groups = Vec::new();
    if !offer.images.is_empty() {
        let label = tr!("Widgets de {name}", name = offer.name);
        let images = offer.images.iter();
        let rows = images.map(|file| Row::picture(control, file, &label));
        groups.push(Group::new(tr!("À l’écran"), rows.collect()));
    }
    if !offer.history.is_empty() {
        let versions = offer.history.iter();
        let rows = versions.map(|(version, notes)| {
            let text = format!("{version}\n{}", shelf::lines(notes));
            Row::note(text, Tone::Neutral)
        });
        groups.push(Group::new(tr!("Nouveautés"), rows.collect()));
    }
    groups
}

/// Identifiants prêtés à ce module, et ceux qu'il attend.
fn lent(control: &Control, id: &str) -> Option<Group> {
    let mut rows: Vec<Row> = control
        .wanting()
        .into_iter()
        .filter(|wanting| wanting.module == id)
        .map(|wanting| {
            Row::open(wanting.need.service.as_str(), show_credentials)
                .status(tr!("À choisir"), Tone::Warning)
                .hint(wanting.why.as_str())
        })
        .collect();
    let known = control.credentials().into_iter();
    let known = known.filter(|known| known.modules.iter().any(|module| module == id));
    rows.extend(known.map(|known| {
        let row = Row::open(known.label.as_str(), show_credentials).hint(known.service.as_str());
        if known.ready {
            row
        } else {
            row.status(tr!("À reconnecter"), Tone::Warning)
        }
    }));
    (!rows.is_empty()).then(|| Group::new(tr!("Comptes"), rows))
}

fn show_credentials(context: &Context) {
    show(context, Section::Credentials);
}

fn show(context: &Context, section: Section) {
    if let Some(window) = context.window() {
        window.global::<State>().set_section(section);
        window.global::<Logic>().invoke_opened(section);
    }
}

/// Qui se sert d'une application, en une phrase.
fn served(manifest: &albertos_host::Manifest) -> &'static str {
    if manifest.serves_house() {
        tr!("Elle sert à toute la maison. Tu pourras choisir qui s’en sert.")
    } else {
        tr!(
            "Chacun a la sienne, avec ses réglages et ses données. Tu auras la tienne tout de suite."
        )
    }
}

/// Page d'un module que l'appareil n'a pas encore.
fn offered(control: &Control, offer: &Offered, shelf: &Shelf) -> Vec<Group> {
    let signed = if offer.signed {
        Row::state(
            tr!("Signée par AlbertOS"),
            offer.author.as_str(),
            Tone::Good,
        )
    } else {
        Row::state(tr!("Non signée"), offer.author.as_str(), Tone::Warning)
            .hint(tr!("Installe-la seulement si tu connais son auteur."))
    };
    let tenths = offer.size.div_ceil(100_000);
    let size = albertos_i18n::decimal(&format!("{}.{}", tenths / 10, tenths % 10));
    let about = tr!("Version {version}", version = offer.version);
    let mut rows = Vec::new();
    if let Some(manifest) = &offer.manifest {
        let asks = shelf::asks(manifest, &Module::default());
        rows.push(Row::note(
            tr!("Elle demande à :\n{asks}", asks),
            Tone::Neutral,
        ));
        rows.push(Row::note(served(manifest), Tone::Neutral));
    }
    rows.push(signed);
    if offer.contract.support == Support::Supported {
        let (id, busy) = (offer.id.clone(), shelf.busy.contains(&offer.id));
        // Ce qu'elle demande est écrit juste au-dessus : l'installer, c'est l'accepter.
        let agreed = offer.manifest.is_some();
        let button = if busy {
            tr!("Installation…")
        } else if agreed {
            tr!("Installer et autoriser")
        } else {
            tr!("Installer")
        };
        let row = Row::button(about, button, move |context| {
            shelf::fetch(&context.control, id.clone(), agreed);
            context.redraw();
        });
        let size = tr!("{size} Mo à télécharger", size);
        rows.push(row.hint(size).main().busy(busy).guarded(&offer.id));
    } else {
        rows.push(
            Row::state(about, tr!("Non prise en charge"), Tone::Danger)
                .hint(shelf::described(&offer.contract)),
        );
    }
    if !shelf.message.is_empty() {
        rows.push(Row::note(shelf.message.as_str(), Tone::Danger));
    }
    let mut groups = vec![Group::new(offer.name.as_str(), rows).about(offer.description.as_str())];
    groups.extend(presented(control, offer));
    groups
}

/// Ce que la personne cherche dans le magasin.
#[derive(Default)]
struct Wanted {
    text: String,
    category: Option<Category>,
}

thread_local! {
    static WANTED: RefCell<Wanted> = RefCell::default();
}

/// Durée permise à ses tâches, s'il peut en faire.
fn duration(id: &str, manifest: &albertos_host::Manifest, settings: &Module) -> Option<Group> {
    manifest.wish(Permission::Background)?;
    let module = id.to_owned();
    let row = Row::text(
        tr!("Durée permise à une tâche, en minutes"),
        settings.minutes.to_string(),
        move |config, text| {
            let own = own(config, &module);
            own.minutes = text
                .parse()
                .map_or(own.minutes, |minutes: u32| minutes.clamp(1, 240));
        },
    );
    let row = row.hint(tr!("De 1 à 240. Plus longue, elle est arrêtée."));
    Some(Group::new(tr!("Travail en arrière-plan"), vec![row]))
}

/// Modules offerts qui répondent à la recherche, puis ceux d'ici que le magasin n'a pas.
fn listed(shelf: &Shelf, installed: &[Status]) -> Vec<Row> {
    let (text, category) = WANTED.with_borrow(|wanted| (fold(&wanted.text), wanted.category));
    let suits = |name: &str, about: &str, own: Category| {
        let content = fold(&format!("{name} {about}"));
        category.is_none_or(|category| category == own)
            && text.split_whitespace().all(|word| content.contains(word))
    };
    let mut rows = Vec::new();
    for offer in &shelf.offers {
        if !suits(&offer.name, &offer.description, offer.category) {
            continue;
        }
        let known = installed.iter().find(|status| status.identity == offer.id);
        let fresh = known.is_some_and(|status| shelf::next(status, &shelf.offers).is_some());
        let id = offer.id.clone();
        let row = Row::open(offer.name.as_str(), move |context| {
            enter(context, vec![id.clone()]);
        });
        let row = row
            .icon(&known_icon(&offer.icon))
            .hint(offer.description.as_str());
        rows.push(if shelf.busy.contains(&offer.id) {
            row.status(tr!("Téléchargement…"), Tone::Neutral)
        } else if offer.contract.support != Support::Supported {
            row.status(tr!("Non prise en charge"), Tone::Danger)
        } else if fresh {
            row.status(tr!("Mettre à jour"), Tone::Warning)
        } else if known.is_some() {
            row.status(tr!("Installée"), Tone::Good)
        } else {
            row
        });
    }
    for status in installed {
        let manifest = status.manifest.as_ref();
        let (about, own) = manifest.map_or(("", Category::Other), |found| {
            (found.description.as_str(), found.category)
        });
        let title = name(status, shelf);
        let listed = shelf.offers.iter().any(|offer| offer.id == status.identity);
        if !listed && suits(&title, about, own) {
            let id = status.id.clone();
            rows.push(
                Row::open(title, move |context| enter(context, vec![id.clone()]))
                    .icon(&icon(status))
                    .hint(about)
                    .status(tr!("Installée"), Tone::Good),
            );
        }
    }
    rows
}

/// De quoi trouver un module ; rien tant qu'ils se voient tous d'un coup d'œil.
fn finder(shelf: &Shelf) -> Vec<Row> {
    let mut present: Vec<Category> = shelf.offers.iter().map(|offer| offer.category).collect();
    present.sort_unstable();
    present.dedup();
    let (text, chosen) = WANTED.with_borrow(|wanted| (wanted.text.clone(), wanted.category));
    let search = Row::text(tr!("Chercher"), text, |_, _| {}).example(tr!("météo, radio…"));
    let search = search.act(|context, input| {
        if let Input::Text(text) = input {
            WANTED.with_borrow_mut(|wanted| wanted.text = text);
            context.redraw();
        }
    });
    let mut names = vec![tr!("Toutes").to_owned()];
    names.extend(present.iter().map(|one| one.title().to_owned()));
    let current = chosen.map_or(Some(0), |chosen| {
        rank(&present, &chosen).map(|place| place + 1)
    });
    let pick = Row::pick(tr!("Catégorie"), names, current, move |context, index| {
        let category = index.checked_sub(1).and_then(|place| present.get(place));
        WANTED.with_borrow_mut(|wanted| wanted.category = category.copied());
        context.redraw();
    });
    vec![search, pick]
}

/// Modules qui attendent la personne : un accord, ou une mise à jour.
fn awaited(shelf: &Shelf, installed: &[Status], config: &Config) -> Option<Group> {
    let rows = installed.iter().filter_map(|status| {
        let own = config.modules.get(&status.id);
        // Un module que la personne a éteint n'attend rien.
        let off = own.is_some_and(|own| !own.enabled && !own.approved.is_empty())
            || !owner_of(&status.id).is_empty();
        let waits = status.state == Condition::Waiting && !allowed(status, config) && !off;
        let next = shelf::next(status, &shelf.offers);
        let hint = match next {
            _ if waits => tr!("Lis ce qu’elle demande avant de la démarrer.").to_owned(),
            Some(next) => tr!("Version {version} disponible", version = next.version),
            None => return None,
        };
        let id = status.id.clone();
        let row = Row::open(name(status, shelf), move |context| {
            enter(context, vec![id.clone()]);
        });
        let state = if waits {
            tr!("À autoriser")
        } else {
            tr!("Mettre à jour")
        };
        Some(
            row.icon(&icon(status))
                .hint(hint)
                .status(state, Tone::Warning),
        )
    });
    let rows: Vec<Row> = rows.collect();
    (!rows.is_empty()).then(|| Group::new(tr!("T’attendent"), rows))
}

/// Page Magasin : la liste, ou le module ouvert, installé ou non.
pub(super) fn store(control: &Control, config: &Config, os: bool) -> (Vec<Group>, String) {
    let (shelf, installed, path) = (shelf::look(), control.installed(), inside());
    if let Some(id) = path.first() {
        let mut all = entries(control).into_iter();
        let known = |entry: &Entry| entry.base.identity == *id || entry.base.id == base_of(id);
        if let Some(entry) = all.find(known) {
            let title = name(&entry.base, &shelf);
            if let Some(found) = list_form(control, &entry, &path) {
                return (found, title);
            }
            return (detail(control, &entry, &shelf, config), title);
        }
        if let Some(offer) = shelf.offers.iter().find(|offer| offer.id == *id) {
            return (offered(control, offer, &shelf), offer.name.clone());
        }
    }
    let mut groups: Vec<Group> = awaited(&shelf, &installed, config).into_iter().collect();
    let mut rows = listed(&shelf, &installed);
    if rows.is_empty() && !shelf.offers.is_empty() {
        rows.push(Row::note(
            tr!("Aucune application ne correspond."),
            Tone::Neutral,
        ));
    } else if shelf.offers.is_empty() {
        let text = if config.update.url.is_empty() {
            tr!("Indique l’adresse des versions pour voir les applications offertes.").to_owned()
        } else if shelf.searching {
            tr!("Recherche en cours…").to_owned()
        } else if shelf.message.is_empty() {
            tr!("Le magasin est vide.").to_owned()
        } else {
            shelf.message.clone()
        };
        rows.push(Row::note(text, Tone::Neutral));
    } else if !shelf.message.is_empty() {
        rows.push(Row::note(shelf.message.as_str(), Tone::Danger));
    }
    // Au premier démarrage, la liste suffit.
    if !shelf.offers.is_empty() && config.welcomed {
        groups.push(Group::new("", finder(&shelf)));
    }
    groups.push(Group::new(tr!("Applications"), rows));
    if !config.welcomed {
        return (groups, String::new());
    }
    let mut updates = vec![
        Row::toggle(
            tr!("Mettre à jour la nuit"),
            config.update.modules,
            |config, on| config.update.modules = on,
        )
        .hint(tr!(
            "Seulement les applications signées par AlbertOS, et si la nouvelle version ne demande rien de plus. Les autres attendent ton accord."
        )),
    ];
    if !config.update.url.is_empty() {
        updates.push(
            Row::button(
                tr!("Liste des applications"),
                if shelf.searching {
                    tr!("Recherche en cours…")
                } else {
                    tr!("Actualiser")
                },
                |context| {
                    shelf::search(&context.control);
                    context.redraw();
                },
            )
            .busy(shelf.searching),
        );
    }
    // Dans l'image, cette adresse se règle avec les mises à jour.
    if !os || config.update.url.is_empty() {
        updates.push(device::address(config));
    }
    groups.push(Group::new(tr!("Mises à jour des applications"), updates));
    (groups, String::new())
}

/// Passe à la page du module `id`.
pub(super) fn show_module(context: &Context, id: &str) {
    show(context, Section::Modules);
    enter(context, vec![id.to_owned()]);
}
