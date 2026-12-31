//! Page Identifiants : ce que des modules attendent, puis ce que garde le coffre.

use std::cell::RefCell;
use std::rc::Rc;

use albertos_admin::pass::{Connect, Field, Task};
use albertos_admin::{Backend, Supply};
use albertos_core::config::{Config, Secret};
use albertos_core::vault::{Content, Credential, Kind};
use albertos_host::{Asking, Digits, SettingKind, Wanting};
use albertos_i18n::tr;

use super::{Context, Group, Input, Nature, Row, Tone, enter, inside, phone, when};
use crate::control::Control;

/// Début du chemin d'une demande, qui n'est pas un numéro d'identifiant.
const NEED: &str = "need";

/// Ce que la personne est en train de saisir.
#[derive(Default)]
struct Typed {
    label: String,
    username: String,
    secret: Secret,
    message: String,
}

thread_local! {
    static TYPED: RefCell<Typed> = RefCell::default();
}

pub(super) fn forget() {
    TYPED.take();
}

fn nature(kind: Kind) -> &'static str {
    match kind {
        Kind::Token => tr!("Clé ou jeton"),
        Kind::Login => tr!("Compte et mot de passe"),
        Kind::Account => tr!("Compte en ligne"),
    }
}

/// Champ gardé ici jusqu'à « Enregistrer » : un compte s'enregistre en entier.
fn field(row: Row, put: impl Fn(&mut Typed, String) + 'static) -> Row {
    row.act(move |context, input| {
        let text = match input {
            Input::Text(text) => text.trim().to_owned(),
            Input::Clear => String::new(),
            Input::Number(_) | Input::Phone | Input::Find => return,
        };
        TYPED.with_borrow_mut(|typed| {
            put(typed, text);
            typed.message.clear();
        });
        context.redraw();
    })
}

/// Champs d'un identifiant de cette sorte.
fn fields(kind: Kind, named: bool) -> Vec<Row> {
    TYPED.with_borrow(|typed| {
        let mut rows = Vec::new();
        if named {
            let row = Row::text(tr!("Nom"), typed.label.as_str(), |_, _| {});
            let row = row
                .hint(tr!("Pour le reconnaître, comme « Compte de Léa »."))
                .example(tr!("Mon compte"));
            rows.push(field(row, |typed, text| typed.label = text));
        }
        if kind == Kind::Login {
            let row =
                Row::text(tr!("Compte"), typed.username.as_str(), |_, _| {}).typed(Nature::Address);
            let row = row.hint(tr!("Adresse de courriel ou nom d’utilisateur."));
            rows.push(field(row, |typed, text| typed.username = text));
        }
        let label = if kind == Kind::Login {
            tr!("Mot de passe")
        } else {
            tr!("Clé ou jeton")
        };
        let row = Row::secret(label, &typed.secret, |_, _| {}).here();
        rows.push(field(row, |typed, text| typed.secret = Secret::new(text)));
        if !typed.message.is_empty() {
            rows.push(Row::note(typed.message.as_str(), Tone::Danger));
        }
        rows
    })
}

/// Ouvre un compte sur la page de son service, depuis un téléphone : l'écran n'a pas de
/// navigateur.
/// `sign_up` : page où créer ce compte, s'il y en a une à proposer.
pub(super) fn connect(service: &str, label: &str, asking: Asking, sign_up: &str) -> Row {
    let task = Task {
        title: service.to_owned(),
        about: tr!(
            "Tu te connectes sur la page du service. AlbertOS ne voit pas ton mot de passe."
        )
        .to_owned(),
        connect: Some(Connect {
            service: service.to_owned(),
            asking,
            sign_up: sign_up.to_owned(),
        }),
        ..Task::default()
    };
    Row::button(label, tr!("Avec un téléphone"), move |context| {
        phone::ask(context, task.clone(), |context, _| {
            enter(context, Vec::new());
        });
    })
}

/// Les mêmes champs, à remplir tous ensemble sur un téléphone.
fn by_phone(
    kind: Kind,
    title: &str,
    about: String,
    named: bool,
    done: impl Fn(&Context) + 'static,
) -> Row {
    let login = kind == Kind::Login;
    let field = |label: &str, hint: &str, secret| Field {
        label: label.to_owned(),
        hint: hint.to_owned(),
        secret,
        kind: "text",
        digits: Digits::default(),
        optional: false,
    };
    let mut fields = Vec::new();
    if named {
        let hint = tr!("Pour le reconnaître, comme « Compte de Léa ».");
        fields.push(Field {
            optional: true,
            ..field(tr!("Nom"), hint, false)
        });
    }
    if login {
        let hint = tr!("Adresse de courriel ou nom d’utilisateur.");
        fields.push(Field {
            kind: Nature::Address.name(),
            ..field(tr!("Compte"), hint, false)
        });
    }
    let secret = if login {
        tr!("Mot de passe")
    } else {
        tr!("Clé ou jeton")
    };
    fields.push(field(secret, "", true));
    let task = Task {
        title: title.to_owned(),
        about,
        fields,
        connect: None,
    };
    let done = Rc::new(done);
    let label = tr!("Plus facile avec un vrai clavier");
    Row::button(label, tr!("Avec un téléphone"), move |context| {
        let done = Rc::clone(&done);
        phone::ask(context, task.clone(), move |context, answers| {
            let mut answers = answers.into_iter();
            let mut next = || answers.next().unwrap_or_default();
            TYPED.with_borrow_mut(|typed| {
                if named {
                    next().reveal().clone_into(&mut typed.label);
                }
                if login {
                    next().reveal().clone_into(&mut typed.username);
                }
                typed.secret = next();
                typed.message.clear();
            });
            done(context);
        });
    })
}

/// Ce qui est saisi, si tout y est.
fn complete(kind: Kind) -> Option<(String, Content)> {
    TYPED.with_borrow_mut(|typed| {
        if typed.secret.is_empty() || kind == Kind::Login && typed.username.is_empty() {
            tr!("Il manque encore quelque chose.").clone_into(&mut typed.message);
            return None;
        }
        let content = Content {
            username: typed.username.clone(),
            secret: typed.secret.clone(),
        };
        Some((typed.label.clone(), content))
    })
}

/// Page d'une demande : prêter un identifiant connu, en ajouter un, ou refuser.
fn asked(control: &Control, wanting: &Wanting) -> Vec<Group> {
    let need = &wanting.need;
    let source = &wanting.source;
    let mut about = vec![Row::value(tr!("Service"), need.service.as_str())];
    if !wanting.why.is_empty() {
        about.push(Row::value(tr!("Raison"), wanting.why.as_str()));
    }
    about.push(Row::value(tr!("Il servira vers"), need.hosts.join(", ")));
    let (module, name) = (wanting.module.clone(), need.name.clone());
    about.push(
        Row::button(tr!("Ne pas le donner"), tr!("Refuser"), move |context| {
            let result = context.control.refuse(&module, &name);
            forget();
            enter(context, Vec::new());
            context.report(result);
        })
        .danger(""),
    );
    let mut groups = vec![
        Group::new(tr!("{source} demande un compte", source), about).about(tr!(
            "Il s’en servira sans jamais voir le mot de passe, et seulement vers ces adresses."
        )),
    ];
    let known = control.fitting(&wanting.module, need);
    if !known.is_empty() {
        let rows = known.into_iter().map(|known| {
            if need.kind == Kind::Account && !known.covers(need) {
                let asking = Asking {
                    module: wanting.module.clone(),
                    need: need.name.clone(),
                    credential: known.id,
                    ..Asking::default()
                };
                let row = connect(&need.service, &known.label, asking, "");
                return row.hint(tr!("Il lui manque des droits, ou il est à reconnecter."));
            }
            let (module, name, id) = (wanting.module.clone(), need.name.clone(), known.id);
            Row::button(known.label, tr!("Utiliser"), move |context| {
                let supply = Supply::Known { id: id.clone() };
                let result = context.control.supply(&module, &name, supply);
                if result.is_ok() {
                    forget();
                    enter(context, Vec::new());
                }
                context.report(result);
            })
            .guarded(&wanting.module)
        });
        groups.push(Group::new(tr!("Déjà enregistrés"), rows.collect()));
    }
    if need.kind == Kind::Account {
        let asking = Asking {
            module: wanting.module.clone(),
            need: need.name.clone(),
            ..Asking::default()
        };
        let rows = vec![connect(&need.service, tr!("Se connecter"), asking, "")];
        groups.push(Group::new(tr!("Relier un compte"), rows).about(tr!(
            "Tu te connectes sur la page du service. AlbertOS ne voit pas ton mot de passe."
        )));
        return groups;
    }
    let (kind, title) = (need.kind, need.service.clone());
    let about = tr!("Il servira vers : {hosts}", hosts = need.hosts.join(", "));
    let mut rows = fields(kind, true);
    let wanting = wanting.clone();
    let send = move |context: &Context| {
        let Some((label, content)) = complete(wanting.need.kind) else {
            return context.redraw();
        };
        let supply = Supply::New { label, content };
        let (module, need) = (&wanting.module, &wanting.need.name);
        match context.control.supply(module, need, supply) {
            Ok(()) => {
                forget();
                enter(context, Vec::new());
            }
            Err(error) => {
                TYPED.with_borrow_mut(|typed| error.message().clone_into(&mut typed.message));
                context.redraw();
            }
        }
    };
    rows.push(Row::button("", tr!("Enregistrer et utiliser"), send.clone()).main());
    rows.push(by_phone(kind, &title, about, true, send));
    groups.push(Group::new(tr!("Ajouter un compte"), rows));
    groups
}

/// Page d'un identifiant : le remplacer ou le supprimer, jamais le relire.
fn detail(control: &Control, known: &Credential, names: &dyn Fn(&str) -> String) -> Vec<Group> {
    let users = known.modules.iter().map(|id| names(id)).collect::<Vec<_>>();
    let users = if users.is_empty() {
        tr!("Aucune application").to_owned()
    } else {
        users.join(", ")
    };
    let mut rows = vec![
        Row::value(tr!("Service"), known.service.as_str()),
        Row::value(tr!("Type"), nature(known.kind)),
        Row::value(tr!("Applications qui s’en servent"), users),
        Row::value(
            tr!("Dernier usage"),
            known.used.map_or_else(|| tr!("Jamais").to_owned(), when),
        ),
    ];
    if !known.ready {
        rows.push(Row::note(
            tr!("Le service le refuse : saisis-le de nouveau."),
            Tone::Danger,
        ));
    }
    rows.extend(owner(control, known));
    let id = known.id.clone();
    rows.push(
        Row::button(
            tr!("Supprimer ce compte"),
            tr!("Supprimer"),
            move |context| {
                let result = context.control.remove_credential(&id);
                if result.is_ok() {
                    enter(context, Vec::new());
                }
                context.report(result);
            },
        )
        .danger(tr!(
            "Supprimer ce compte ? Les applications qui s’en servent n’y auront plus accès."
        ))
        .guarded(&known.id),
    );
    if known.kind == Kind::Account {
        let asking = Asking {
            credential: known.id.clone(),
            ..Asking::default()
        };
        let row = connect(&known.service, tr!("Reconnecter"), asking, "");
        rows.insert(0, if known.ready { row } else { row.main() });
    }
    let mut groups = vec![Group::new(known.label.as_str(), rows)];
    if known.kind == Kind::Account {
        return groups;
    }
    let mut rows = fields(known.kind, false);
    let (id, kind) = (known.id.clone(), known.kind);
    let send = move |context: &Context| {
        let Some((_, content)) = complete(kind) else {
            return context.redraw();
        };
        let result = context.control.replace_credential(&id, &content);
        if result.is_ok() {
            forget();
        }
        context.report(result);
    };
    rows.push(Row::button("", tr!("Remplacer"), send.clone()).main());
    rows.push(by_phone(kind, &known.label, String::new(), false, send));
    groups.push(Group::new(tr!("Remplacer"), rows).about(tr!(
        "Ce qui est enregistré ne se relit pas, mais se remplace pour toutes les applications à la fois."
    )));
    groups
}

/// À qui est l'identifiant ; un administrateur peut prendre celui de la maison, ou lui donner
/// le sien.
fn owner(control: &Control, known: &Credential) -> Option<Row> {
    let who = control.who();
    if who.id().is_empty() {
        return None;
    }
    let mine = !known.owner.is_empty();
    if !who.is_admin() {
        return Some(Row::value(tr!("À qui il est"), tr!("À toi seulement")));
    }
    let (id, me) = (known.id.clone(), who.id().to_owned());
    let names = [tr!("À toute la maison"), tr!("À toi seulement")];
    let names = names.map(ToOwned::to_owned).to_vec();
    let row = Row::pick(
        tr!("À qui il est"),
        names,
        Some(usize::from(mine)),
        move |context, index| {
            let owner = if index == 1 { me.as_str() } else { "" };
            context.report(context.control.give_credential(&id, owner));
        },
    );
    Some(row.hint(tr!(
        "Pris à la maison, les applications des autres ne s’en servent plus."
    )))
}

/// Services où l'on peut ouvrir un compte.
fn services(config: &Config) -> Group {
    let accounts = &config.accounts;
    let rows = vec![
        Row::text(
            tr!("Microsoft : numéro d’application"),
            accounts.microsoft.as_str(),
            |config, text| text.clone_into(&mut config.accounts.microsoft),
        )
        .hint(tr!(
            "Inscrit dans Microsoft Entra, pour Outlook et les autres."
        )),
        Row::text(
            tr!("Autre service : nom"),
            accounts.server.name.as_str(),
            |config, text| text.clone_into(&mut config.accounts.server.name),
        )
        .hint(tr!(
            "Celui que l’application demande. Le service suit la norme OpenID Connect."
        )),
        Row::text(
            tr!("Autre service : adresse"),
            accounts.server.issuer.as_str(),
            |config, text| {
                // La clé ne suit pas vers un autre serveur.
                if config.accounts.server.issuer != text {
                    config.accounts.server.secret = Secret::default();
                }
                text.clone_into(&mut config.accounts.server.issuer);
            },
        )
        .typed(Nature::Address)
        .example("https://comptes.exemple.ca"),
        Row::text(
            tr!("Autre service : numéro d’application"),
            accounts.server.client.as_str(),
            |config, text| text.clone_into(&mut config.accounts.server.client),
        ),
        Row::secret(
            tr!("Autre service : clé"),
            &accounts.server.secret,
            |config, key| config.accounts.server.secret = key,
        )
        .hint(tr!("Seulement si le service en demande une.")),
    ];
    Group::new(tr!("Services de comptes en ligne"), rows).advanced()
}

/// Secrets saisis dans les réglages d'un module : ils y restent, et cette page les rappelle.
fn elsewhere(control: &Control, config: &Config) -> Vec<Row> {
    let all = control.installed().into_iter();
    all.filter_map(|status| {
        let settings = config.modules.get(&status.id)?;
        let manifest = status.manifest.as_ref()?;
        let secrets = manifest.settings.iter().filter(|setting| {
            setting.kind == SettingKind::Secret
                && settings
                    .settings
                    .get(&setting.key)
                    .is_some_and(|value| !value.is_empty())
        });
        let mut names: Vec<String> = secrets.map(|setting| setting.label.clone()).collect();
        let listed = settings.grants.values().map(|grant| grant.secrets.len());
        let listed = u64::try_from(listed.sum::<usize>()).unwrap_or(0);
        if listed > 0 {
            names.push(albertos_i18n::trn!(
                listed,
                "{n} mot de passe",
                "{n} mots de passe"
            ));
        }
        let id = status.id.clone();
        (!names.is_empty()).then(|| {
            Row::open(manifest.name.as_str(), move |context| {
                super::modules::show_module(context, &id);
            })
            .hint(names.join(", "))
        })
    })
    .collect()
}

/// Page Identifiants, ou ce qui y est ouvert.
pub(super) fn page(control: &Control, config: &Config) -> (Vec<Group>, String) {
    let modules = control.installed();
    let names = |id: &str| {
        let status = modules.iter().find(|status| status.id == id);
        let manifest = status.and_then(|status| status.manifest.as_ref());
        manifest.map_or_else(|| id.to_owned(), |manifest| manifest.name.clone())
    };
    let (wanting, kept) = (control.wanting(), control.credentials());
    let path = inside();
    match path.as_slice() {
        [first, module, need] if first == NEED => {
            let mut open = wanting.iter();
            let found = open.find(|one| one.module == *module && one.need.name == *need);
            if let Some(found) = found {
                return (asked(control, found), found.source.clone());
            }
        }
        [id] => {
            if let Some(found) = kept.iter().find(|known| known.id == *id) {
                return (detail(control, found, &names), found.label.clone());
            }
        }
        _ => {}
    }
    let mut groups = Vec::new();
    if !wanting.is_empty() {
        let rows = wanting.into_iter().map(|one| {
            let path = vec![NEED.to_owned(), one.module.clone(), one.need.name.clone()];
            Row::open(
                tr!(
                    "{source} : {service}",
                    source = one.source,
                    service = one.need.service
                ),
                move |context| {
                    forget();
                    enter(context, path.clone());
                },
            )
            .hint(one.why)
            .status(tr!("À décider"), Tone::Warning)
        });
        groups.push(Group::new(
            tr!("Demandés par une application"),
            rows.collect(),
        ));
    }
    let rows: Vec<Row> = kept
        .iter()
        .map(|known| {
            let id = known.id.clone();
            let users: Vec<String> = known.modules.iter().map(|id| names(id)).collect();
            let row = Row::open(known.label.as_str(), move |context: &Context| {
                forget();
                enter(context, vec![id.clone()]);
            })
            .hint(format!(
                "{} · {}\n{}",
                known.service,
                nature(known.kind),
                users.join(", ")
            ));
            if known.ready {
                row
            } else {
                row.status(tr!("À refaire"), Tone::Danger)
            }
        })
        .collect();
    let rows = if rows.is_empty() {
        vec![Row::note(
            tr!("Rien pour l’instant. Une application qui a besoin d’un compte te le demandera."),
            Tone::Neutral,
        )]
    } else {
        rows
    };
    groups.push(Group::new(tr!("Gardés par AlbertOS"), rows).about(tr!(
        "Saisis une fois, ils servent aux applications que tu choisis. Aucune ne voit un mot de passe."
    )));
    if control.who().is_admin() {
        groups.push(services(config));
    }
    let own = elsewhere(control, config);
    if !own.is_empty() {
        groups.push(
            Group::new(tr!("Dans les réglages d’une application"), own).about(tr!(
                "Ils ne servent qu’à lui, et il ne les voit pas non plus."
            )),
        );
    }
    (groups, String::new())
}
