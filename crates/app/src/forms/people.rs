//! Page Profils : les personnes de la maison, et ce que chacune peut faire.

use std::cell::RefCell;
use std::iter;

use albertos_admin::{Backend, Change};
use albertos_core::config::{Config, Secret};
use albertos_core::people::{COLORS, Person, check_password};
use albertos_i18n::{tr, trn};

use super::{Context, Group, Input, Row, Tone, enter, inside};
use crate::control::Control;
use crate::profile;

/// Chemin du formulaire d'un nouveau profil ; aucun numéro n'a ce nom.
const NEW: &str = "new";
/// Minutes de calme proposées ; 0 : jamais.
const DELAYS: [u16; 6] = [1, 2, 5, 10, 30, 0];

/// Profil que l'on prépare.
#[derive(Default)]
struct Typed {
    name: String,
    color: u8,
    admin: bool,
    password: Secret,
    /// Pourquoi le mot de passe tapé est refusé.
    refused: String,
}

thread_local! {
    static TYPED: RefCell<Typed> = RefCell::default();
    /// Code de secours à noter : montré une seule fois.
    static CODE: RefCell<String> = RefCell::default();
}

/// Montre `code` à la prochaine ouverture de la page.
pub(crate) fn show_rescue(code: String) {
    CODE.set(code);
}

/// Oublie ce qui n'est pas à montrer à quelqu'un d'autre.
pub(super) fn forget() {
    TYPED.take();
    CODE.take();
}

fn colors() -> Vec<String> {
    let names: [&str; COLORS as usize] = [
        tr!("Bleu"),
        tr!("Vert"),
        tr!("Jaune"),
        tr!("Corail"),
        tr!("Violet"),
        tr!("Turquoise"),
    ];
    names.map(ToOwned::to_owned).to_vec()
}

/// Applique un changement, et garde le code de secours qu'il peut rendre.
fn alter(context: &Context, change: Change) -> Result<(), albertos_core::Error> {
    let code = context.control.alter_people(change)?;
    if let Some(code) = code {
        show_rescue(code);
    }
    if let Some(window) = context.window() {
        profile::show(&window, &context.control);
    }
    Ok(())
}

fn color_row(current: u8, choose: impl Fn(&Context, u8) + 'static) -> Row {
    Row::pick(
        tr!("Couleur"),
        colors(),
        Some(current.into()),
        move |context, index| {
            choose(context, u8::try_from(index).unwrap_or(0));
            context.redraw();
        },
    )
}

/// Prénom, couleur et droits d'un nouveau profil ; le NIP se tape dans sa fenêtre.
fn creation(first: bool) -> Group {
    let (name, color, admin, password) = TYPED.with_borrow(|typed| {
        let admin = typed.admin || first;
        let password = admin.then(|| typed.password.clone());
        (
            typed.name.clone(),
            typed.color,
            admin,
            password.unwrap_or_default(),
        )
    });
    let mut rows = vec![
        Row::text(tr!("Prénom"), name.as_str(), |_, _| {}).act(|context, input| {
            if let Input::Text(text) = input {
                TYPED.with_borrow_mut(|typed| text.trim().clone_into(&mut typed.name));
                context.redraw();
            }
        }),
        color_row(color, |_, color| {
            TYPED.with_borrow_mut(|typed| typed.color = color);
        }),
    ];
    if !first {
        rows.push(
            Row::toggle(tr!("Administrateur"), admin, |_, _| {})
                .act(|context, input| {
                    let on = matches!(input, Input::Number(1));
                    TYPED.with_borrow_mut(|typed| typed.admin = on);
                    context.redraw();
                })
                .hint(tr!("Il règle l’appareil, les applications et les profils.")),
        );
    }
    if admin {
        rows.push(new_password(&password));
        rows.extend(refusal());
    }
    let button = Row::button(
        tr!("Il ne reste que le NIP"),
        tr!("Choisir le NIP"),
        move |context| {
            let Some(window) = context.window() else {
                return;
            };
            let (context, name, password) = (context.clone(), name.clone(), password.clone());
            profile::choose_pin(&window, None, move |pin| {
                let change = Change::Add {
                    name: name.clone(),
                    pin: Secret::new(pin),
                    color,
                    admin,
                    password: password.clone(),
                };
                if first {
                    let code = context.control.alter_people(change)?;
                    TYPED.take();
                    profile::welcome(code);
                    return Ok(());
                }
                alter(&context, change)?;
                TYPED.take();
                enter(&context, Vec::new());
                Ok(())
            });
        },
    )
    .main();
    // Qui n'a pas le code de l'appareil ne s'en fait pas administrateur.
    rows.push(button.guarded(NEW));
    if first {
        Group::new(tr!("Premier profil"), rows).about(tr!(
            "Il règle l’appareil et crée les autres. Chacun ouvre le sien à l’écran avec son NIP."
        ))
    } else {
        Group::new(tr!("Nouveau profil"), rows)
    }
}

/// Vrai si ce mot de passe convient ; sinon, `refusal` dit pourquoi, sous le champ.
fn accepted(text: &str) -> bool {
    let refused = check_password(text).err();
    let refused = refused.map_or_else(String::new, |error| error.message().to_owned());
    let good = refused.is_empty();
    TYPED.with_borrow_mut(|typed| typed.refused = refused);
    good
}

fn refusal() -> Option<Row> {
    let refused = TYPED.with_borrow(|typed| typed.refused.clone());
    (!refused.is_empty()).then(|| Row::note(refused, Tone::Danger))
}

/// Mot de passe de l'administration, choisi avec le profil. Refusé, il se dit tout de suite, et
/// non après le NIP.
fn new_password(typed: &Secret) -> Row {
    Row::secret(tr!("Mot de passe d’administration"), typed, |_, _| {})
        .act(|context, input| {
            match input {
                Input::Text(text) => {
                    let text = text.trim();
                    if accepted(text) {
                        TYPED.with_borrow_mut(|typed| typed.password = Secret::new(text));
                    }
                }
                Input::Clear => TYPED.with_borrow_mut(|typed| typed.password = Secret::default()),
                _ => return,
            }
            context.redraw();
        })
        .hint(tr!(
            "Pour régler l’appareil dans un navigateur : 10 caractères au moins."
        ))
        .here()
}

/// Mot de passe de l'administration ; mieux tapé sur un téléphone.
fn password(person: &Person) -> Row {
    let kept = if person.password { "x" } else { "" };
    let id = person.id.clone();
    let mut row = Row::secret(
        tr!("Mot de passe d’administration"),
        &Secret::new(kept),
        |_, _| {},
    );
    // Il se remplace, il ne s'efface pas : pas de corbeille.
    row.shown.on = false;
    row.act(move |context, input| {
        let Input::Text(text) = input else {
            return;
        };
        if accepted(text.trim()) {
            let change = Change::Password {
                id: id.clone(),
                password: Secret::new(text.trim()),
            };
            context.report(alter(context, change));
        }
        context.redraw();
    })
    .hint(if person.password {
        tr!("Il ouvre l’administration dans un navigateur. Le NIP ne sert qu’ici.")
    } else {
        tr!("À choisir pour ouvrir l’administration dans un navigateur : 10 caractères au moins.")
    })
    // Un code QR photographié par un autre lui donnerait l'administration.
    .here()
    .guarded(&person.id)
}

/// Dernière étape du premier démarrage : ce qui protège l'administration.
pub(super) fn finish(control: &Control) -> Vec<Group> {
    let household = control.household();
    let Some(person) = household.here().filter(|person| !person.password) else {
        return Vec::new();
    };
    vec![
        Group::new(
            tr!("Régler depuis un téléphone ou un ordinateur"),
            iter::once(password(&person)).chain(refusal()).collect(),
        )
        .about(tr!(
            "Choisis d’abord ton mot de passe. L’adresse à ouvrir s’affichera ensuite."
        )),
    ]
}

/// Page d'une personne ; `admin` : vue par qui règle l'appareil.
fn detail(person: &Person, admin: bool, me: bool) -> Vec<Group> {
    let edited = |edit: fn(&mut Person, String, i32)| {
        let person = person.clone();
        move |context: &Context, text: String, number: i32| {
            let mut person = person.clone();
            edit(&mut person, text, number);
            let change = Change::Edit {
                id: person.id,
                name: person.name,
                color: person.color,
                admin: person.admin,
            };
            context.report(alter(context, change));
        }
    };
    let (rename, paint) = (
        edited(|person, text, _| person.name = text),
        edited(|person, _, color| person.color = u8::try_from(color).unwrap_or(0)),
    );
    let own = person.clone();
    let mut rows = vec![
        Row::text(tr!("Prénom"), person.name.as_str(), |_, _| {}).act(move |context, input| {
            if let Input::Text(text) = input {
                rename(context, text, 0);
            }
        }),
        color_row(person.color, move |context, color| {
            paint(context, String::new(), color.into());
        }),
        Row::button(tr!("NIP"), tr!("Changer"), move |context| {
            let Some(window) = context.window() else {
                return;
            };
            let (context, id) = (context.clone(), own.id.clone());
            profile::choose_pin(&window, Some(&own), move |pin| {
                let pin = Secret::new(pin);
                alter(
                    &context,
                    Change::Pin {
                        id: id.clone(),
                        pin,
                    },
                )?;
                context.redraw();
                Ok(())
            });
        })
        .hint(tr!(
            "Le changer ferme ses pages ouvertes dans un navigateur."
        ))
        .guarded(&person.id),
    ];
    if admin && person.admin {
        rows.push(password(person));
        rows.extend(refusal());
    }
    if admin {
        let grant = edited(|person, _, on| person.admin = on == 1);
        rows.push(
            Row::toggle(tr!("Administrateur"), person.admin, |_, _| {})
                .act(move |context, input| {
                    let on = i32::from(matches!(input, Input::Number(1)));
                    grant(context, String::new(), on);
                })
                .hint(tr!("Il règle l’appareil, les applications et les profils."))
                .guarded(&person.id),
        );
    }
    if admin && !me {
        let id = person.id.clone();
        rows.push(
            Row::button(tr!("Supprimer ce profil"), tr!("Supprimer"), move |context| {
                let result = alter(context, Change::Remove { id: id.clone() });
                if result.is_ok() {
                    enter(context, Vec::new());
                }
                context.report(result);
            })
            .hint(tr!(
                "Partent avec lui : ses pages, ses rappels, ses conversations, ses comptes, et ce que ses applications gardaient."
            ))
            .danger(tr!(
                "Supprimer {name} ? Impossible de revenir en arrière.",
                name = person.name
            ))
            .guarded(&person.id),
        );
    }
    vec![Group::new(person.name.as_str(), rows)]
}

/// Le code à noter, à la place de la page.
fn rescue_page(code: String) -> Vec<Group> {
    vec![
        Group::new(
            tr!("Code de secours"),
            vec![
                Row::value(tr!("À noter maintenant"), code),
                Row::button("", tr!("Je l’ai noté"), |context| {
                    CODE.take();
                    context.redraw();
                })
                .main(),
            ],
        )
        .about(tr!(
            "Il remplace le NIP d’un administrateur qui l’a oublié. Garde-le ailleurs que sur cet appareil : il ne sera plus jamais montré."
        )),
    ]
}

/// Page Profils, ou la personne qui y est ouverte.
pub(super) fn page(control: &Control, config: &Config) -> (Vec<Group>, String) {
    let code = CODE.with_borrow(Clone::clone);
    if !code.is_empty() {
        return (rescue_page(code), String::new());
    }
    let (people, who) = (control.household(), control.who());
    if people.is_empty() {
        return (vec![creation(true)], String::new());
    }
    let admin = who.is_admin();
    let all = people.list();
    if !admin {
        let me = all.iter().find(|person| person.id == who.id());
        return (
            me.map_or_default(|me| detail(me, false, true)),
            String::new(),
        );
    }
    match inside().first().map(String::as_str) {
        Some(NEW) => return (vec![creation(false)], tr!("Nouveau profil").to_owned()),
        Some(id) => {
            if let Some(person) = all.iter().find(|person| person.id == id) {
                let groups = detail(person, true, person.id == who.id());
                return (groups, person.name.clone());
            }
        }
        None => {}
    }
    let mut rows: Vec<Row> = all
        .iter()
        .map(|person| {
            let id = person.id.clone();
            let role = if person.admin {
                tr!("Administrateur")
            } else {
                tr!("Membre")
            };
            Row::open(person.name.as_str(), move |context| {
                TYPED.take();
                enter(context, vec![id.clone()]);
            })
            .hint(role)
        })
        .collect();
    rows.push(
        Row::button(tr!("Une personne de plus"), tr!("Ajouter"), |context| {
            TYPED.take();
            enter(context, vec![NEW.to_owned()]);
        })
        .hint(tr!(
            "Elle aura ses pages, ses rappels, ses conversations et ses comptes, protégés par son NIP."
        )),
    );
    (
        vec![
            Group::new(tr!("Personnes"), rows),
            shared(config),
            secours(),
        ],
        String::new(),
    )
}

/// Ce qui vaut pour tous les profils.
fn shared(config: &Config) -> Group {
    let after = config.profiles.leave_after;
    let names = DELAYS.map(|minutes| {
        if minutes == 0 {
            tr!("Jamais").to_owned()
        } else {
            trn!(minutes, "Après {n} minute", "Après {n} minutes")
        }
    });
    let current = DELAYS.iter().position(|&minutes| minutes == after);
    let mut rows = vec![
        Row::choice(
            tr!("Fermer le profil"),
            names.to_vec(),
            current,
            |config, index| {
                config.profiles.leave_after = DELAYS[index.min(DELAYS.len() - 1)];
            },
        )
        .hint(tr!(
            "Sans geste ni parole pendant ce temps, l’écran revient à la maison."
        ))
        // Le raccourcir ferait aussi cesser de redemander le NIP.
        .always_guarded("leave"),
    ];
    if after == 0 {
        rows.push(Row::note(
            tr!("Ton profil reste ouvert jusqu’au prochain redémarrage. Toute personne devant l’écran voit tes pages, tes rappels et tes conversations. Ton NIP est redemandé pour installer, autoriser, ou changer un profil."),
            Tone::Warning,
        ));
    }
    Group::new(tr!("Écran"), rows)
    .about(tr!(
        "Sans profil ouvert, Albert ne se sert que des applications permises à tous. Chacune se règle sur sa page."
    ))
}

fn secours() -> Group {
    Group::new(
        tr!("Code de secours"),
        vec![
            Row::button(tr!("Le remplacer"), tr!("Nouveau code"), |context| {
                context.report(alter(context, Change::Rescue));
            })
            .danger(tr!("L’ancien code ne vaudra plus rien."))
            .guarded("rescue"),
        ],
    )
    .about(tr!(
        "Il remplace le NIP d’un administrateur qui l’a oublié."
    ))
}
