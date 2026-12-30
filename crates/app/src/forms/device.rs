//! Pages de l'appareil : fichiers, accès, tâches, journal et matériel.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_admin::Backend;
use albertos_admin::device::{Hardware, Load};
use albertos_core::config::{Config, Secret};
use albertos_core::database::Search;
use albertos_core::journal::Kind as Exchange;
use albertos_core::reminder::{Action, Kind, Reminder, State as Progress};
use albertos_core::work::{Outcome, Work};
use albertos_i18n::{tr, trn};
use albertos_ui::{MainWindow, State};
use slint::ComponentHandle;

use super::{Group, Input, Row, Tone, enter, inside, rank, when};
use crate::control::{self, Control};
use crate::hardware as probe;
use crate::helper::Helper;
use crate::works;

/// Tailles proposées, en pour cent ; 0 suit l'écran.
const SIZES: [u16; 8] = [0, 100, 110, 125, 140, 150, 175, 200];
/// Échanges montrés à la fois dans le journal.
const SHOWN: u32 = 60;

/// Taille des réglages, à côté de celle de la page de repos.
pub(super) fn sizes(window: &MainWindow, config: &Config) -> Vec<Group> {
    let largest = window.global::<State>().get_scale_largest();
    let offered: Vec<u16> = SIZES
        .into_iter()
        .filter(|size| i32::from(*size) <= largest)
        .collect();
    let names = offered.iter().map(|size| match size {
        0 => tr!("Automatique").to_owned(),
        size => format!("{size} %"),
    });
    let current = config.display.settings_scale;
    let row = Row::pick(
        tr!("Taille des réglages"),
        names.collect(),
        rank(&offered, &current),
        move |context, index| {
            let size = offered.get(index).copied().unwrap_or_default();
            // Rien d'autre ne dépend de cette taille : ni la voix ni les modules ne reprennent.
            let result = context
                .control
                .change(|config| config.display.settings_scale = size);
            if let Some(window) = context.window() {
                crate::zoom::choose_settings(&window, size);
            }
            context.report(result);
        },
    )
    .hint(tr!("Se lisent de près : ils peuvent être plus petits."));
    vec![Group::new(tr!("Réglages"), vec![row])]
}

/// Place prise ou accordée, en gigaoctets.
fn gigabytes(kilobytes: u64) -> String {
    let tenths = kilobytes.saturating_mul(10) / 1_048_576;
    tr!(
        "{size} Go",
        size = albertos_i18n::decimal(&format!("{}.{}", tenths / 10, tenths % 10))
    )
}

/// Page Mes fichiers.
pub(super) fn files(control: &Control, config: &Config, os: bool) -> Vec<Group> {
    if !os {
        let folder = control::files(control.folder()).display().to_string();
        return vec![
            Group::new(
                tr!("Mes fichiers"),
                vec![Row::value(tr!("Dossier"), folder)],
            )
            .about(tr!(
                "Dépose ta musique, tes photos et tes vidéos dans ce dossier de l’ordinateur."
            )),
        ];
    }
    let share = control::share(&Helper::default());
    let mut rows = vec![
        Row::toggle(
            tr!("Ouvrir le dossier sur le réseau de la maison"),
            config.share.enabled,
            |config, on| config.share.enabled = on,
        )
        .guarded("share"),
        Row::secret(
            tr!("Mot de passe du dossier"),
            &config.share.password,
            |config, password| config.share.password = password,
        )
        .hint(tr!("Au moins 8 signes. Le compte s’appelle « media »."))
        .guarded("share"),
        Row::text(
            tr!("Place, en gigaoctets"),
            config.share.limit.to_string(),
            |config, text| config.share.limit = text.parse().unwrap_or(config.share.limit),
        )
        .hint(tr!(
            "0 : la moitié du disque libre au moment de l’ouverture."
        )),
    ];
    if !share.message.is_empty() {
        rows.push(Row::note(share.message, Tone::Danger));
    } else if share.open {
        let host = share.host;
        rows.push(Row::value(
            tr!("Sous Windows"),
            format!("\\\\{host}.local\\media"),
        ));
        rows.push(Row::value(
            tr!("Sur un Mac ou sous Linux"),
            format!("smb://{host}.local/media"),
        ));
        rows.push(Row::value(
            tr!("Place prise"),
            tr!(
                "{used} sur {limit}",
                used = gigabytes(share.used),
                limit = gigabytes(share.limit)
            ),
        ));
    }
    vec![Group::new(tr!("Dossier partagé"), rows).about(tr!(
        "Dépose de la musique, des photos et des vidéos depuis un ordinateur : elles apparaissent dans la page Média, sous « Mes fichiers »."
    ))]
}

/// Page Compléments en ligne.
pub(super) fn online(config: &Config) -> Vec<Group> {
    vec![
        Group::new(
            tr!("Compléments en ligne"),
            vec![
                Row::toggle(
                    tr!("Chercher les pochettes manquantes"),
                    config.online.covers,
                    |config, on| config.online.covers = on,
                )
                .hint(tr!(
                    "Par MusicBrainz et Cover Art Archive, avec le titre et l’artiste."
                )),
                Row::toggle(
                    tr!("Reconnaître les morceaux sans titre"),
                    config.online.recognize,
                    |config, on| config.online.recognize = on,
                )
                .hint(tr!(
                    "Pour une radio ou une entrée ligne, et pour une pochette introuvable ailleurs. Une empreinte de huit secondes part vers Shazam, sans accord officiel : ce service peut cesser de répondre."
                )),
                Row::toggle(
                    tr!("Loupe du lecteur"),
                    config.online.ask,
                    |config, on| config.online.ask = on,
                )
                .hint(tr!(
                    "Une seule recherche par toucher, par Shazam aussi. Éteinte, elle redemande ton accord."
                )),
            ],
        )
        .about(tr!(
            "Éteints au départ : ces services apprennent ce que tu écoutes. Rien ne vient jamais du micro."
        )),
    ]
}

/// D'où viennent les versions.
pub(super) fn address(config: &Config) -> Row {
    Row::text(
        tr!("Adresse des versions"),
        config.update.url.as_str(),
        |config, text| text.clone_into(&mut config.update.url),
    )
    .hint(tr!(
        "Dossier où les versions sont publiées. La signature de chaque version est vérifiée."
    ))
    .example("https://exemple.ca/albertos")
}

/// Fin de la page À propos : tout effacer. Seulement d'ici : une session volée dans un navigateur
/// ne doit pas pouvoir le faire.
pub(super) fn erase(os: bool) -> Vec<Group> {
    if !os {
        return Vec::new();
    }
    let row = Row::button(
        tr!("Tout effacer"),
        tr!("Réinitialiser l’appareil"),
        |context| {
            if let Err(error) = Helper::default().ask("reset", &[]) {
                context.control.report(&error);
            }
        },
    )
    .hint(tr!(
        "Remet l’appareil comme à sa sortie d’usine. La version du système reste la même."
    ))
    .danger(tr!(
        "Tout effacer ? Réglages, conversations, jetons, applications ajoutées, fichiers du dossier partagé, réseaux Wi-Fi et clés SSH seront perdus. Rien ne permet de les retrouver."
    ))
    .always_guarded("reset");
    vec![Group::new(tr!("Réinitialisation"), vec![row])]
}

/// Fin de la page Mises à jour.
pub(super) fn source(config: &Config) -> Vec<Group> {
    vec![Group::new(tr!("Source"), vec![address(config)])]
}

/// Page Accès, sous l'adresse de l'administration.
pub(super) fn access(config: &Config, os: bool, locked: bool) -> Vec<Group> {
    let code = Row::secret(tr!("Nouveau code"), &config.admin.code, |config, code| {
        // Effacé, le code reste : l'administration serait ouverte à tous.
        if !code.is_empty() {
            config.admin.code = Secret::new(code.reveal().to_ascii_uppercase());
        }
    })
    .hint(tr!(
        "Au moins 6 lettres ou chiffres, sans accent. Les majuscules ne comptent pas."
    ))
    // Un téléphone relié par un code QR ne doit pas pouvoir s'ouvrir l'administration.
    .here();
    // Avec des profils, chacun a son NIP.
    let mut groups = Vec::new();
    if locked {
        groups.push(
            Group::new(tr!("Code d’accès"), vec![code])
                .about(tr!("Le changer déconnecte tous les navigateurs.")),
        );
    }
    if os {
        let keys = config.ssh.keys.lines().filter(|key| !key.trim().is_empty());
        let count = u64::try_from(keys.count()).unwrap_or(0);
        let mut rows = vec![
            Row::toggle(tr!("Ouvrir SSH"), config.ssh.enabled, |config, on| {
                config.ssh.enabled = on;
            })
            .guarded("ssh"),
            Row::text(tr!("Ajouter une clé publique"), "", |config, text| {
                if !text.is_empty() {
                    let keys = config.ssh.keys.trim_end();
                    config.ssh.keys = format!("{keys}\n{text}").trim_start().into();
                }
            })
            .hint(tr!(
                "Longue à taper : colle-la plutôt depuis l’administration."
            ))
            .guarded("ssh")
            .example("ssh-ed25519 AAAA…"),
        ];
        if count > 0 {
            rows.push(
                Row::button(
                    trn!(count, "{n} clé autorisée", "{n} clés autorisées"),
                    tr!("Tout retirer"),
                    |context| {
                        super::save(
                            context,
                            Rc::new(|config| {
                                config.ssh.keys.clear();
                                config.ssh.enabled = false;
                            }),
                        );
                    },
                )
                .danger(tr!("Retirer toutes les clés et fermer SSH ?")),
            );
        }
        groups.push(
            Group::new(tr!("Accès SSH"), rows)
                .about(tr!(
                    "Pour dépanner l’appareil en ligne de commande, en tant que root. Laisse-le fermé le reste du temps."
                ))
                .advanced(),
        );
    }
    groups
}

/// Moment d'une échéance, et son rythme.
fn due(item: &Reminder) -> String {
    let when = when(item.due);
    let repeat = item.repeat.label();
    if repeat.is_empty() {
        when
    } else {
        format!("{when} · {repeat}")
    }
}

/// Page Tâches : programmées, rappels, minuteurs, puis ce qui est arrivé.
pub(super) fn tasks(control: &Control) -> Vec<Group> {
    let row = |item: Reminder| {
        let id = item.id;
        let done = item.state == Progress::Done;
        let title = if item.title.is_empty() {
            tr!("Minuteur").to_owned()
        } else {
            item.title.clone()
        };
        let mut lines = vec![if matches!(item.state, Progress::Paused { .. }) {
            tr!("En pause").to_owned()
        } else {
            due(&item)
        }];
        if !item.body.is_empty() {
            lines.insert(0, item.body.clone());
        }
        if item.failed {
            lines.push(tr!("Dernier essai en échec").to_owned());
        }
        let button = if done {
            tr!("Écarter")
        } else {
            tr!("Annuler")
        };
        let row = Row::button(title, button, |_| {}).hint(lines.join("\n"));
        let row = if item.kind == Kind::Task {
            row.also(tr!("Lancer maintenant"))
        } else {
            row
        };
        row.act(move |context, input| {
            let action = match input {
                Input::Number(2) => Action::RunNow,
                _ => Action::Dismiss,
            };
            context.report(context.control.remind(id, action));
        })
    };
    let works = Backend::works(control);
    let (running, ended): (Vec<Work>, Vec<Work>) =
        works.into_iter().partition(|work| work.outcome.is_none());
    let busy: Vec<u64> = running.iter().map(|work| work.reminder).collect();
    let mut all = control.schedule();
    // Ce qui est à un autre s'annonce dans le volet, pas ici.
    all.retain(|item| control.may_touch(item.id).is_ok());
    // Une tâche qui travaille n'est plus à venir : c'est la même ligne, plus haut.
    all.retain(|item| item.kind != Kind::Task || !busy.contains(&item.id));
    let known: Vec<u64> = all.iter().map(|item| item.id).collect();
    let of = |belongs: fn(&Reminder) -> bool| -> Vec<Row> {
        all.iter()
            .filter(|item| belongs(item))
            .cloned()
            .map(row)
            .collect()
    };
    let groups = [
        Group::new(tr!("En cours"), running.iter().map(under_way).collect()),
        Group::new(tr!("À venir : tâches"), of(|item| item.kind == Kind::Task)).about(tr!(
            "L’assistant les fait seul, en silence, et ne prévient que s’il y a quelque chose à signaler."
        )),
        Group::new(
            tr!("À venir : rappels"),
            of(|item| item.kind == Kind::Reminder && item.state != Progress::Done),
        )
        .about(tr!("Affichés et lus à l’heure dite.")),
        Group::new(
            tr!("Minuteurs"),
            of(|item| item.kind == Kind::Timer && item.state != Progress::Done),
        ),
        Group::new(tr!("À lire"), of(|item| item.state == Progress::Done))
            .about(tr!("Ce qui est arrivé et n’a pas encore été écarté.")),
        Group::new(
            tr!("Terminées"),
            ended
                .iter()
                .take(ENDED)
                .map(|work| over(work, &known))
                .collect(),
        ),
    ];
    let mut shown: Vec<Group> = groups
        .into_iter()
        .filter(|group| !group.rows.is_empty())
        .collect();
    if shown.is_empty() {
        shown.push(Group::new(
            tr!("Rien de programmé"),
            vec![Row::note(
                tr!(
                    "Demande à Albert : « rappelle-moi de sortir les poubelles à 20 h », « vérifie la maison toutes les heures »."
                ),
                Tone::Neutral,
            )],
        ));
    }
    if control.who().is_admin() {
        shown.push(widget(control));
    }
    shown
}

/// La tuile facultative des tâches.
fn widget(control: &Control) -> Group {
    let on = control.config().display.tasks;
    Group::new(
        tr!("Page de repos"),
        vec![
            Row::toggle(tr!("Montrer les tâches"), on, |config, on| {
                config.display.tasks = on;
            })
            .hint(tr!("Un widget avec celles en cours, puis les prochaines.")),
        ],
    )
}

/// Travaux finis montrés à l'écran.
const ENDED: usize = 10;

fn under_way(work: &Work) -> Row {
    let id = work.id;
    let mut row = Row::button(work.title.as_str(), tr!("Arrêter"), move |context| {
        context.report(context.control.stop_work(id));
    });
    row = row.hint(works::about(work));
    row.danger("")
}

/// Un travail fini ; `known` dit quelles tâches programmées existent encore.
fn over(work: &Work, known: &[u64]) -> Row {
    let outcome = work.outcome.unwrap_or(Outcome::Done);
    let tone = match outcome {
        Outcome::Done => Tone::Good,
        Outcome::Failed => Tone::Danger,
        Outcome::Stopped | Outcome::Interrupted => Tone::Neutral,
    };
    let task = work.reminder;
    if task != 0 && known.contains(&task) {
        let hint = format!("{} · {}", outcome.title(), works::ending(work));
        return Row::button(work.title.as_str(), tr!("Relancer"), move |context| {
            context.report(context.control.remind(task, Action::RunNow));
        })
        .hint(hint);
    }
    Row::state(work.title.as_str(), outcome.title(), tone).hint(works::ending(work))
}

fn nature(kind: Exchange) -> &'static str {
    match kind {
        Exchange::Tool => tr!("Outil"),
        Exchange::Http => "HTTP",
        Exchange::Socket => "WebSocket",
        Exchange::Action => tr!("Bouton"),
        Exchange::Tile => tr!("Tuile"),
        Exchange::Log => tr!("Message"),
        Exchange::Lifecycle => tr!("Démarrage et panne"),
        Exchange::Model => tr!("Modèle"),
        Exchange::Notice => tr!("Notification"),
        Exchange::Database => tr!("Base de données"),
    }
}

thread_local! {
    /// Filtres du journal : la source, et seulement les échecs.
    static FILTER: RefCell<(String, bool)> = RefCell::default();
}

/// Montre le journal de `source`.
pub(super) fn follow(source: &str) {
    FILTER.with_borrow_mut(|filter| *filter = (source.to_owned(), false));
}

/// Page Journal, ou l'échange qui y est ouvert.
pub(super) fn journal(control: &Control) -> (Vec<Group>, String) {
    let (source, failed) = FILTER.with_borrow(Clone::clone);
    let found = control.journal().search(&Search {
        source: source.clone(),
        failed,
        until: u64::MAX,
        limit: SHOWN,
        who: control.who(),
        ..Search::default()
    });
    if let Some(id) = inside().first().and_then(|id| id.parse::<u64>().ok()) {
        let Some(entry) = found.into_iter().find(|entry| entry.id == id) else {
            return (Vec::new(), String::new());
        };
        let mut rows = vec![
            Row::value(tr!("Moment"), when(entry.time)),
            Row::value(tr!("Source"), entry.source.as_str()),
            Row::value(tr!("Type"), nature(entry.kind)),
        ];
        if let Some(length) = entry.duration {
            rows.push(Row::value(tr!("Durée"), format!("{length} ms")));
        }
        let mut groups = vec![Group::new(entry.summary.as_str(), rows)];
        if !entry.detail.is_empty() {
            let tone = if entry.failed {
                Tone::Danger
            } else {
                Tone::Neutral
            };
            groups.push(Group::new(
                tr!("Contenu"),
                vec![Row::note(entry.detail.as_str(), tone)],
            ));
        }
        return (groups, nature(entry.kind).to_owned());
    }
    // Les modules installés d'abord : le journal peut être vide.
    let mut sources = vec![String::new(), "assistant".to_owned()];
    sources.extend(control.installed().into_iter().map(|status| status.id));
    if !sources.contains(&source) {
        sources.push(source.clone());
    }
    let names = sources.iter().map(|name| match name.as_str() {
        "" => tr!("Toutes").to_owned(),
        name => name.to_owned(),
    });
    let filters = vec![
        Row::pick(
            tr!("Source"),
            names.collect(),
            rank(&sources, &source),
            move |context, index| {
                let source = sources.get(index).cloned().unwrap_or_default();
                FILTER.with_borrow_mut(|filter| filter.0 = source);
                context.redraw();
            },
        ),
        Row::toggle(tr!("Échecs seulement"), failed, |_, _| {}).act(|context, input| {
            if let Input::Number(value) = input {
                FILTER.with_borrow_mut(|filter| filter.1 = value != 0);
                context.redraw();
            }
        }),
    ];
    let rows: Vec<Row> = found
        .into_iter()
        .map(|entry| {
            let id = entry.id.to_string();
            let about = format!(
                "{} · {} · {}",
                when(entry.time),
                entry.source,
                nature(entry.kind)
            );
            let row = Row::open(entry.summary, move |context| {
                enter(context, vec![id.clone()]);
            })
            .hint(about);
            if entry.failed {
                row.status(tr!("Échec"), Tone::Danger)
            } else {
                row
            }
        })
        .collect();
    let rows = if rows.is_empty() {
        vec![Row::note(tr!("Aucun échange ne correspond"), Tone::Neutral)]
    } else {
        rows
    };
    let groups = vec![
        Group::new(tr!("Montrer"), filters),
        Group::new(tr!("Échanges"), rows).about(tr!(
            "Les plus récents d’abord. Les jetons sont masqués, mais l’état de ta maison peut y paraître."
        )),
    ];
    (groups, String::new())
}

/// Ce que la page Matériel a lu.
#[derive(Default)]
struct Look {
    hardware: Option<Hardware>,
    before: Option<Load>,
}

thread_local! {
    static LOOK: Arc<Mutex<Look>> = Arc::default();
}

/// Lit le matériel à côté : c'est lent, et l'écran ne doit pas s'arrêter.
pub(super) fn look(control: &Control) {
    let look = LOOK.with(Arc::clone);
    let control = control.clone();
    tokio::task::spawn_blocking(move || {
        let found = control.hardware();
        look.lock().unwrap_or_else(PoisonError::into_inner).hardware = Some(found);
    });
}

/// Activité d'un cœur entre deux lectures, de 0 à 1.
#[expect(
    clippy::cast_precision_loss,
    reason = "un rapport à montrer en pour cent"
)]
fn activity(before: (u64, u64), now: (u64, u64)) -> f32 {
    let total = now.1.saturating_sub(before.1);
    if total == 0 {
        return 0.0;
    }
    (now.0.saturating_sub(before.0) as f32 / total as f32).clamp(0.0, 1.0)
}

fn percent(part: f32) -> String {
    format!("{:.0} %", part * 100.0)
}

/// Page Matériel.
#[expect(
    clippy::cast_precision_loss,
    reason = "un rapport à montrer en pour cent"
)]
pub(super) fn hardware() -> Vec<Group> {
    let look = LOOK.with(Arc::clone);
    let mut look = look.lock().unwrap_or_else(PoisonError::into_inner);
    let now = probe::load();
    let before = look.before.replace(now.clone());
    let processor = match (
        before.as_ref().and_then(|load| load.cores.first()),
        now.cores.first(),
    ) {
        (Some(before), Some(now)) => activity(*before, *now),
        _ => 0.0,
    };
    let memory = if now.memory_total == 0 {
        0.0
    } else {
        now.memory_used as f32 / now.memory_total as f32
    };
    let mut load = vec![
        Row::progress(
            tr!("Processeur : {part}", part = percent(processor)),
            processor,
        ),
        Row::progress(tr!("Mémoire : {part}", part = percent(memory)), memory),
    ];
    load.extend(
        now.temperatures
            .iter()
            .map(|(name, degrees)| Row::value(tr!("Sonde {name}", name), format!("{degrees} °C"))),
    );
    let mut groups = vec![Group::new(tr!("Charge"), load)];
    let Some(found) = &look.hardware else {
        groups.push(Group::new(
            tr!("Appareil"),
            vec![Row::note(tr!("Lecture du matériel…"), Tone::Neutral)],
        ));
        return groups;
    };
    groups.extend(found.groups.iter().map(|group| {
        let rows = group
            .facts
            .iter()
            .map(|(label, value)| Row::value(*label, value.as_str()));
        Group::new(group.title.as_str(), rows.collect())
    }));
    let broken: Vec<&str> = found
        .services
        .iter()
        .filter(|service| service.active == "failed")
        .map(|service| service.name.as_str())
        .collect();
    let services = if broken.is_empty() {
        Row::state(tr!("Services"), tr!("Aucun service en échec."), Tone::Good)
    } else {
        Row::state(tr!("Services"), broken.join(", "), Tone::Danger)
    };
    let errors = found.messages.iter().filter(|message| message.failed);
    let errors = u64::try_from(errors.count()).unwrap_or(0);
    groups.push(
        Group::new(
            tr!("Système"),
            vec![
                services,
                Row::value(
                    tr!("Messages du système"),
                    trn!(errors, "{n} erreur", "{n} erreurs"),
                ),
                Row::value(
                    tr!("Périphériques PCI et USB"),
                    found.peripherals.len().to_string(),
                ),
            ],
        )
        .about(tr!(
            "Le détail, et un rapport à copier, sont dans l’administration."
        )),
    );
    groups
}
