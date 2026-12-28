//! Pages Modules et Magasin.

use std::rc::Rc;

use albertos_admin::Backend;
use albertos_core::config::{Config, Module, Secret, ToolMode};
use albertos_core::reach::{allows, withdraw};
use albertos_host::{Setting, SettingKind, State as Condition, Status, Support, Tool};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, ModulePick, Section, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{
    Context, Group, Row, Tone, device, enter, inside, lists, permissions, rank, save, tone,
};
use crate::control::Control;
use crate::shelf::{self, Shelf};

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

/// Vrai si la personne a autorisé ce fichier-là.
pub(super) fn allowed(status: &Status, config: &Config) -> bool {
    let settings = config.modules.get(&status.id);
    settings.is_some_and(|own| own.enabled && own.approved == status.digest)
}

fn condition(status: &Status, config: &Config) -> (&'static str, Tone) {
    match status.state {
        Condition::Loading => (tr!("Lecture en cours"), Tone::Neutral),
        Condition::Running => (tr!("En marche"), Tone::Good),
        Condition::Failed => (tr!("En panne"), Tone::Danger),
        Condition::Waiting => match config.modules.get(&status.id) {
            Some(own) if !own.enabled && !own.approved.is_empty() => {
                (tr!("Désactivé"), Tone::Neutral)
            }
            _ => (tr!("À autoriser"), Tone::Warning),
        },
    }
}

/// Ouvre le module de ce rang.
pub(super) fn pick(context: &Context, index: usize) {
    if let Some(status) = context.control.modules().status().into_iter().nth(index) {
        enter(context, vec![status.id]);
    }
}

/// Page Modules : la liste, et le module ouvert. Sans choix, le premier.
pub(super) fn modules(
    window: &MainWindow,
    control: &Control,
    config: &Config,
) -> (Vec<Group>, String) {
    let (all, shelf, path) = (control.modules().status(), shelf::look(), inside());
    let opened = path.first();
    let index = opened.and_then(|id| all.iter().position(|status| status.id == *id));
    let picks = all.iter().map(|status| {
        let (state, color) = condition(status, config);
        let next = shelf::next(status, &shelf.offers);
        let version = status.manifest.as_ref().map(|found| &found.version);
        ModulePick {
            id: status.id.as_str().into(),
            name: name(status, &shelf).into(),
            about: match (next, version) {
                (Some(next), _) => tr!("Version {version} disponible", version = next.version),
                (None, Some(version)) if !version.is_empty() => {
                    tr!("Version {version}", version)
                }
                _ => String::new(),
            }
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
    let Some(status) = all.get(index.unwrap_or(0)) else {
        state.set_module_current(-1);
        return (Vec::new(), String::new());
    };
    state.set_module_current(i32::try_from(index.unwrap_or(0)).unwrap_or(-1));
    let title = index.map_or_else(String::new, |_| name(status, &shelf));
    if let [_, list, item @ ..] = path.as_slice()
        && let Some(found) = lists::form(control, status, list, item.first())
    {
        return (found, title);
    }
    (detail(control, status, &shelf, config), title)
}

/// Réglages d'un module dans `config`.
pub(super) fn own<'a>(config: &'a mut Config, id: &str) -> &'a mut Module {
    config.modules.entry(id.to_owned()).or_default()
}

/// Page d'un module.
#[expect(
    clippy::too_many_lines,
    reason = "les groupes de la page, l'un après l'autre"
)]
fn detail(control: &Control, status: &Status, shelf: &Shelf, config: &Config) -> Vec<Group> {
    let id = status.id.clone();
    let settings = config.modules.get(&id).cloned().unwrap_or_default();
    let title = name(status, shelf);
    let about = status
        .manifest
        .as_ref()
        .map(|found| found.description.clone());
    let (state, color) = condition(status, config);
    let version = status.manifest.as_ref().map_or("", |found| &found.version);
    let version = if version.is_empty() {
        tr!("Version inconnue").to_owned()
    } else {
        tr!("Version {version}", version)
    };
    let mut head = vec![Row::state(version, state, color).hint(status.identity.as_str())];
    if let Some(next) = shelf::next(status, &shelf.offers) {
        let store = next.id.clone();
        let busy = shelf.busy.contains(&next.id);
        let signed = if next.signed {
            tr!("Signée par AlbertOS.")
        } else {
            tr!("Non signée : installe-la seulement si tu connais son auteur.")
        };
        let notes = shelf::lines(&next.notes);
        head.push(
            Row::button(
                tr!("Version {version} disponible", version = next.version),
                if busy {
                    tr!("Téléchargement…")
                } else {
                    tr!("Mettre à jour")
                },
                move |context| {
                    shelf::fetch(&context.control, store.clone());
                    context.redraw();
                },
            )
            .hint(format!("{signed}\n{notes}").trim_end())
            .main()
            .busy(busy),
        );
    }
    let readable = status
        .contract
        .as_ref()
        .is_none_or(|contract| contract.support == Support::Supported);
    if let Some(contract) = &status.contract {
        let tone = if readable {
            Tone::Neutral
        } else {
            Tone::Danger
        };
        head.push(Row::note(shelf::described(contract), tone));
    }
    // Le contrat dit déjà pourquoi un module non pris en charge ne marche pas.
    if readable && let Some(error) = &status.error {
        head.push(Row::note(error.as_str(), Tone::Danger));
    }
    let on = allowed(status, config);
    if on {
        let module = id.clone();
        head.push(
            Row::toggle(tr!("Autoriser ce module"), true, move |config, on| {
                own(config, &module).enabled = on;
            })
            .hint(tr!(
                "Il peut joindre les adresses permises et offrir ses outils à l’assistant."
            )),
        );
    }
    let source = id.clone();
    head.push(
        Row::open(tr!("Ses échanges"), move |context| {
            device::follow(&source);
            if let Some(window) = context.window() {
                window.global::<State>().set_section(Section::Journal);
                window.global::<Logic>().invoke_opened(Section::Journal);
            }
        })
        .hint(tr!("Ce qu’il envoie et reçoit.")),
    );
    let module = id.clone();
    head.push(
        Row::button(tr!("Retirer ce module"), tr!("Retirer"), move |context| {
            let result = context.control.uninstall(&module);
            if result.is_ok() {
                enter(context, Vec::new());
            }
            context.report(result);
        })
        .hint(tr!(
            "Ses réglages, ses jetons et ses données partent avec lui."
        ))
        .danger(tr!(
            "Retirer {name} ? Impossible de revenir en arrière.",
            name = title
        )),
    );
    let head = Group::new(title, head).about(about.unwrap_or_default());
    let Some(manifest) = status.manifest.as_ref().filter(|_| readable) else {
        return vec![head];
    };
    if !on {
        let changed = !shelf::asked(status, Some(&settings)).is_empty();
        let (module, digest) = (id, status.digest.clone());
        let hosts = manifest.hosts.clone();
        let button = if changed {
            tr!("Accepter cette version")
        } else {
            tr!("Autoriser ce module")
        };
        let rows = vec![
            Row::note(shelf::asks(manifest, &settings), Tone::Neutral),
            Row::button("", button, move |context| {
                let status = context.control.modules().status();
                // Seulement le fichier que la personne vient de lire.
                if !status
                    .iter()
                    .any(|one| one.id == module && one.digest == digest)
                {
                    context.redraw();
                    return;
                }
                let (module, digest, hosts) = (module.clone(), digest.clone(), hosts.clone());
                save(
                    context,
                    Rc::new(move |config| {
                        let own = own(config, &module);
                        // Rallumer la même version garde les adresses que la personne a choisies.
                        if own.approved != digest {
                            shelf::permit(&mut own.hosts, &hosts);
                        }
                        own.enabled = true;
                        digest.clone_into(&mut own.approved);
                    }),
                );
            })
            .main(),
        ];
        let title = if changed {
            tr!("Une nouvelle version attend ton accord")
        } else {
            tr!("Ce module demande")
        };
        return vec![Group::new(title, rows), head];
    }
    let mut groups = vec![head];
    let tool_named = |tool: &str| manifest.tools.iter().any(|known| known.name == tool);
    let mine: Vec<Row> = manifest
        .settings
        .iter()
        .filter(|setting| !tool_named(&setting.tool))
        .map(|item| setting(&id, item, &settings, &manifest.settings))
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
    if !manifest.tools.is_empty() {
        let rows = manifest.tools.iter().flat_map(|item| {
            let mode = settings.tools.get(&item.name).copied().unwrap_or(item.mode);
            let own = manifest
                .settings
                .iter()
                .filter(|setting| mode != ToolMode::Off && setting.tool == item.name);
            let mut rows = vec![tool(&id, item, mode)];
            rows.extend(own.map(|item| setting(&id, item, &settings, &manifest.settings)));
            rows
        });
        groups.push(
            Group::new(tr!("Outils"), rows.collect()).about(tr!("Quand l’assistant les utilise.")),
        );
    }
    if !manifest.channels.is_empty() {
        groups.push(Group::new(
            tr!("Notifications"),
            vec![
                Row::open(tr!("Régler ses notifications"), |context| {
                    if let Some(window) = context.window() {
                        window.global::<State>().set_section(Section::Notices);
                        window.global::<Logic>().invoke_opened(Section::Notices);
                    }
                })
                .hint(tr!("Affichées, silencieuses, analysées ou ignorées.")),
            ],
        ));
    }
    groups.extend(permissions::of_module(status, &settings));
    groups.push(hosts(&id, manifest, &settings));
    if manifest.keeps() {
        groups.push(storage(&id, status.used, &settings));
    }
    groups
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
                "Le module pourra joindre cette adresse. En changer efface le jeton enregistré."
            ))
            .example(item.default.as_str())
        }
        SettingKind::Text => Row::text(label, value, move |config, text| {
            put(config, Secret::new(text));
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
                tr!("Le module ne dit pas à quoi sert cette adresse.").to_owned()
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
        tr!("Ce module ne demande aucune adresse fixe.")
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
            .hint(tr!("{spent} Mo. Seul ce module lit ces données.", spent))
            .danger(tr!(
                "Effacer ces données ? Impossible de revenir en arrière."
            )),
        );
    }
    Group::new(tr!("Données"), rows)
}

/// Modules offerts, chacun avec son bouton.
fn offers(shelf: &Shelf, installed: &[Status]) -> Vec<Row> {
    let mut rows = Vec::new();
    for offer in &shelf.offers {
        let known = installed.iter().find(|status| status.identity == offer.id);
        let fresh = known.is_some_and(|status| shelf::next(status, &shelf.offers).is_some());
        let signed = if offer.signed {
            tr!("Signé par AlbertOS")
        } else {
            tr!("Non signé")
        };
        let about = format!("{}\n{} · {signed}", offer.description, offer.version);
        let busy = shelf.busy.contains(&offer.id);
        let row = if offer.contract.support != Support::Supported {
            Row::state(offer.name.as_str(), tr!("Non pris en charge"), Tone::Danger)
                .hint(shelf::described(&offer.contract))
        } else if let Some(status) = known.filter(|_| !fresh) {
            let id = status.id.clone();
            Row::open(offer.name.as_str(), move |context| {
                show_module(context, &id);
            })
            .status(tr!("Installé"), Tone::Good)
            .hint(about)
        } else {
            let id = offer.id.clone();
            let button = match (busy, fresh) {
                (true, _) => tr!("Téléchargement…"),
                (false, true) => tr!("Mettre à jour"),
                (false, false) => tr!("Installer"),
            };
            let row = Row::button(offer.name.as_str(), button, move |context| {
                shelf::fetch(&context.control, id.clone());
                context.redraw();
            })
            .hint(about)
            .busy(busy);
            if fresh { row.main() } else { row }
        };
        rows.push(row);
    }
    rows
}

/// Page Magasin.
pub(super) fn store(control: &Control, config: &Config, os: bool) -> Vec<Group> {
    let (shelf, installed) = (shelf::look(), control.modules().status());
    let mut rows = offers(&shelf, &installed);
    let waiting = installed.iter().find(|status| {
        status.state == Condition::Waiting
            && !allowed(status, config)
            && config
                .modules
                .get(&status.id)
                .is_none_or(|own| own.approved.is_empty())
    });
    let mut groups = Vec::new();
    // Ce qu'on vient d'installer attend un accord : inutile de le chercher.
    if let Some(status) = waiting {
        let id = status.id.clone();
        groups.push(Group::new(
            tr!("À autoriser"),
            vec![
                Row::open(name(status, &shelf), move |context| {
                    show_module(context, &id);
                })
                .hint(tr!("Lis ce qu’il demande avant de le démarrer.")),
            ],
        ));
    }
    if rows.is_empty() {
        let text = if config.update.url.is_empty() {
            tr!("Indique l’adresse des versions pour voir les modules offerts.").to_owned()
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
    groups.push(Group::new(tr!("Modules offerts"), rows).about(tr!(
        "Un module téléchargé attend ton accord avant de démarrer."
    )));
    let mut updates = vec![
        Row::toggle(
            tr!("Mettre à jour la nuit"),
            config.update.modules,
            |config, on| config.update.modules = on,
        )
        .hint(tr!(
            "Seulement les modules signés par AlbertOS, et si la nouvelle version ne demande rien de plus. Les autres attendent ton accord."
        )),
    ];
    if !config.update.url.is_empty() {
        updates.push(
            Row::button(
                tr!("Liste des modules"),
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
    groups.push(Group::new(tr!("Mises à jour des modules"), updates));
    groups
}

/// Passe à la page du module `id`.
pub(super) fn show_module(context: &Context, id: &str) {
    if let Some(window) = context.window() {
        window.global::<State>().set_section(Section::Modules);
        window.global::<Logic>().invoke_opened(Section::Modules);
    }
    enter(context, vec![id.to_owned()]);
}
