//! Listes d'un module, comme les trajets : le module les décrit et les garde, cette page les
//! montre. Chaque geste va droit au module, sans passer par la configuration.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use albertos_admin::Backend;
use albertos_host::{Field, FieldKind, Gesture, List, Status};
use albertos_i18n::tr;
use serde_json::{Map, Value, json};

use super::{Context, Group, Input, Nature, Row, Tone, enter};
use crate::control::Control;

/// Élément que l'on ajoute ou que l'on change.
#[derive(Debug, Clone, Default)]
struct Edit {
    /// Son numéro ; aucun pour un nouveau.
    id: Option<Value>,
    values: Map<String, Value>,
    /// Mots de passe déjà gardés par AlbertOS.
    kept: Vec<String>,
    /// Vrai quand le module a compris ces valeurs.
    checked: bool,
    /// Ce qu'il en a dit, puis ce qui l'a arrêté.
    note: String,
    message: String,
    /// Réglages qu'il propose après avoir joint l'appareil.
    more: Vec<Field>,
    busy: bool,
    /// Change à chaque frappe : une réponse en retard ne vaut plus.
    turn: u32,
    /// Vrai une fois enregistré : la page se referme.
    done: bool,
}

#[derive(Debug, Default)]
struct Shelf {
    /// Éléments de chaque liste, ou ce qui empêche de les lire.
    items: BTreeMap<(String, String), Result<Vec<Value>, String>>,
    /// Liste en cours de lecture.
    reading: Vec<(String, String)>,
    edit: Option<Edit>,
}

type Shared = Arc<Mutex<Shelf>>;

thread_local! {
    static LISTS: Shared = Shared::default();
}

fn shared() -> Shared {
    LISTS.with(Arc::clone)
}

fn lock(shelf: &Shared) -> MutexGuard<'_, Shelf> {
    shelf.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Abandonne l'élément en cours d'édition.
pub(super) fn close() {
    lock(&shared()).edit = None;
}

/// Relit une liste ; elle s'affiche au prochain passage.
fn read(control: &Control, module: &str, list: &str) {
    let (shelf, control) = (shared(), control.clone());
    let key = (module.to_owned(), list.to_owned());
    let mut now = lock(&shelf);
    if now.reading.contains(&key) {
        return;
    }
    now.reading.push(key.clone());
    drop(now);
    tokio::spawn(async move {
        let found = control
            .edit(&key.0, &key.1, Gesture::List, &json!({}))
            .await;
        let found = match found {
            Ok(Value::Array(items)) => Ok(items),
            Ok(_) => Ok(Vec::new()),
            Err(error) => Err(error.message().to_owned()),
        };
        let mut shelf = lock(&shelf);
        shelf.reading.retain(|other| *other != key);
        shelf.items.insert(key, found);
    });
}

fn word<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

/// Groupe d'une liste : ses éléments, et de quoi en ajouter un.
pub(super) fn items(control: &Control, module: &str, list: &List) -> Group {
    let key = (module.to_owned(), list.name.clone());
    let shelf = shared();
    let known = lock(&shelf).items.get(&key).cloned();
    let mut rows = Vec::new();
    match known {
        None => {
            read(control, module, &list.name);
            rows.push(Row::note(tr!("Lecture en cours"), Tone::Neutral));
        }
        Some(Err(message)) => {
            let (module, name) = key.clone();
            rows.push(
                Row::button(message, tr!("Réessayer"), move |context| {
                    read(&context.control, &module, &name);
                })
                .hint(tr!("La liste n’a pas pu être lue.")),
            );
        }
        Some(Ok(items)) => {
            if items.is_empty() {
                rows.push(Row::note(tr!("Rien pour l’instant."), Tone::Neutral));
            }
            rows.extend(items.into_iter().map(|item| line(&key, &item)));
        }
    }
    let (module, name) = key;
    let fresh = blank(list);
    rows.push(Row::button("", tr!("Ajouter"), move |context| {
        lock(&shared()).edit = Some(Edit {
            values: fresh.clone(),
            ..Edit::default()
        });
        enter(context, vec![module.clone(), name.clone(), String::new()]);
    }));
    Group::new(list.title.as_str(), rows).about(list.hint.as_str())
}

/// Un élément : le changer, ou le retirer.
fn line((module, list): &(String, String), item: &Value) -> Row {
    let title = word(item, "title").to_owned();
    let (module, list, item) = (module.clone(), list.clone(), item.clone());
    let detail = word(&item, "detail").to_owned();
    Row::button(title, tr!("Retirer"), |_| {})
        .hint(detail)
        .also(tr!("Modifier"))
        .danger(tr!("Retirer « {name} » ?", name = word(&item, "title")))
        .act(move |context, input| {
            if let Input::Number(2) = input {
                let kept = item["secrets"].as_array().into_iter().flatten();
                lock(&shared()).edit = Some(Edit {
                    id: Some(item["id"].clone()),
                    values: item["values"].as_object().cloned().unwrap_or_default(),
                    kept: kept
                        .filter_map(|key| Some(key.as_str()?.to_owned()))
                        .collect(),
                    ..Edit::default()
                });
                let path = vec![module.clone(), list.clone(), word(&item, "id").to_owned()];
                enter(context, path);
                return;
            }
            let (control, module, list) = (context.control.clone(), module.clone(), list.clone());
            // `LISTS` est propre au fil de l'écran : la tâche en garde un clone.
            let (arguments, shelf) = (json!({ "id": item["id"] }), shared());
            tokio::spawn(async move {
                let result = control
                    .edit(&module, &list, Gesture::Delete, &arguments)
                    .await;
                if let Err(error) = result {
                    control.report(&error);
                }
                // Oubliée, la liste se relit au prochain passage.
                lock(&shelf).items.remove(&(module, list));
            });
        })
}

/// Valeurs d'un nouvel élément.
fn blank(list: &List) -> Map<String, Value> {
    let start = |field: &Field| {
        if !field.default.is_null() {
            field.default.clone()
        } else if field.kind == FieldKind::Many {
            json!([])
        } else {
            json!("")
        }
    };
    let fields = list.fields.iter();
    fields
        .map(|field| (field.key.clone(), start(field)))
        .collect()
}

/// Change l'élément en cours d'édition.
fn change(context: &Context, key: &str, value: Value, again: bool) {
    if let Some(edit) = &mut lock(&shared()).edit {
        edit.values.insert(key.to_owned(), value);
        // Un réglage proposé après la vérification ne demande pas de vérifier de nouveau.
        if again {
            edit.turn += 1;
            edit.checked = false;
            edit.note.clear();
            edit.more.clear();
        }
        edit.message.clear();
    }
    context.redraw();
}

/// Lignes d'un champ ; plusieurs valeurs en font une chacune.
fn field(field: &Field, edit: &Edit, again: bool) -> Vec<Row> {
    let key = field.key.clone();
    let value = &edit.values.get(&key).cloned().unwrap_or_default();
    let text = value.as_str().unwrap_or_default().to_owned();
    let label = field.label.as_str();
    let typed = move |context: &Context, input: Input| {
        let text = match input {
            Input::Text(text) => text.trim().to_owned(),
            Input::Clear => String::new(),
            Input::Number(_) | Input::Phone | Input::Find => return,
        };
        change(context, &key, json!(text), again);
    };
    let row = match field.kind {
        FieldKind::Many => {
            let chosen: Vec<String> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|one| Some(one.as_str()?.to_owned()))
                .collect();
            let all: Vec<String> = field.options.iter().map(|one| one.value.clone()).collect();
            let rows = field.options.iter().map(|option| {
                let (chosen, all) = (chosen.clone(), all.clone());
                let (key, value) = (field.key.clone(), option.value.clone());
                Row::toggle(
                    format!("{label} : {}", option.label),
                    chosen.contains(&option.value),
                    |_, _| {},
                )
                .act(move |context, input| {
                    let on = matches!(input, Input::Number(1));
                    let kept = all.iter().filter(|one| {
                        if **one == value {
                            on
                        } else {
                            chosen.contains(one)
                        }
                    });
                    let kept: Vec<&String> = kept.collect();
                    change(context, &key, json!(kept), again);
                })
            });
            return rows.collect();
        }
        FieldKind::Choice => {
            let values: Vec<String> = field.options.iter().map(|one| one.value.clone()).collect();
            let names = field.options.iter().map(|one| one.label.clone()).collect();
            let current = values.iter().position(|value| *value == text);
            let key = field.key.clone();
            Row::pick(label, names, current, move |context, index| {
                if let Some(value) = values.get(index) {
                    change(context, &key, json!(value), again);
                }
            })
        }
        FieldKind::Toggle => {
            let key = field.key.clone();
            Row::toggle(label, text == "yes", |_, _| {}).act(move |context, input| {
                let on = matches!(input, Input::Number(1));
                change(context, &key, json!(if on { "yes" } else { "no" }), again);
            })
        }
        FieldKind::Secret => {
            let kept = !text.is_empty() || edit.kept.contains(&field.key);
            let shown = albertos_core::config::Secret::new(if kept { "•" } else { "" });
            Row::secret(label, &shown, |_, _| {}).act(typed)
        }
        kind => Row::text(label, text, |_, _| {})
            .typed(match kind {
                FieldKind::Url | FieldKind::Email => Nature::Address,
                FieldKind::Number => Nature::Number(field.digits),
                FieldKind::Time => Nature::Time,
                FieldKind::Date => Nature::Date,
                _ => Nature::Text,
            })
            .example(match kind {
                FieldKind::Time => "08:45",
                _ => "",
            })
            .find(&field.find)
            .act(typed),
    };
    vec![row.hint(field.hint.as_str())]
}

/// Formulaire de l'élément ouvert ; rien s'il n'y en a pas.
pub(super) fn form(
    control: &Control,
    status: &Status,
    list: &str,
    item: Option<&String>,
) -> Option<Vec<Group>> {
    let manifest = status.manifest.as_ref()?;
    let described = manifest.lists.iter().find(|known| known.name == list)?;
    let shelf = shared();
    let edit = lock(&shelf).edit.clone()?;
    if edit.done {
        lock(&shelf).edit = None;
        read(control, &status.id, list);
        super::OPEN.with_borrow_mut(|open| {
            open.inside.truncate(1);
            open.stale = true;
        });
        return None;
    }
    let mut rows: Vec<Row> = described
        .fields
        .iter()
        .flat_map(|one| field(one, &edit, true))
        .collect();
    if !edit.note.is_empty() {
        rows.push(Row::note(edit.note.as_str(), Tone::Good));
    }
    rows.extend(edit.more.iter().flat_map(|one| field(one, &edit, false)));
    if !edit.message.is_empty() {
        rows.push(Row::note(edit.message.as_str(), Tone::Danger));
    }
    let (module, name) = (status.id.clone(), list.to_owned());
    let button = if edit.checked {
        tr!("Enregistrer")
    } else {
        tr!("Vérifier")
    };
    let hint = if edit.checked {
        tr!("Enregistre si c’est bien ça, sinon corrige.")
    } else {
        tr!("L’application contrôle ce que tu as saisi.")
    };
    rows.push(
        Row::button("", button, |_| {})
            .hint(hint)
            .main()
            .busy(edit.busy)
            .also(tr!("Annuler"))
            .act(move |context, input| {
                if let Input::Number(2) = input {
                    close();
                    enter(context, vec![module.clone()]);
                } else {
                    send(context, &module, &name);
                }
            }),
    );
    let title = if item.is_none_or(String::is_empty) {
        tr!("Ajouter")
    } else {
        tr!("Modifier")
    };
    Some(vec![
        Group::new(format!("{} : {title}", described.title), rows).about(described.hint.as_str()),
    ])
}

/// Fait vérifier l'élément, ou l'enregistre s'il l'est déjà.
fn send(context: &Context, module: &str, list: &str) {
    let shelf = shared();
    let Some(edit) = ({
        let mut shelf = lock(&shelf);
        shelf.edit.as_mut().filter(|edit| !edit.busy).map(|edit| {
            edit.busy = true;
            edit.message.clear();
            edit.clone()
        })
    }) else {
        return;
    };
    context.redraw();
    let gesture = if edit.checked {
        Gesture::Save
    } else {
        Gesture::Check
    };
    let mut arguments = json!({ "values": edit.values });
    if let Some(id) = &edit.id {
        arguments["id"] = id.clone();
    }
    let (control, module, list) = (context.control.clone(), module.to_owned(), list.to_owned());
    tokio::spawn(async move {
        let answer = control.edit(&module, &list, gesture, &arguments).await;
        let mut shelf = lock(&shelf);
        // Fermé entre-temps, ou rempli autrement pendant la recherche.
        let Some(now) = shelf.edit.as_mut() else {
            return;
        };
        now.busy = false;
        if now.turn != edit.turn {
            return;
        }
        match (answer, gesture) {
            (Err(error), _) => error.message().clone_into(&mut now.message),
            (Ok(_), Gesture::Save) => now.done = true,
            (Ok(answer), _) => {
                if let Some(values) = answer["values"].as_object() {
                    now.values.clone_from(values);
                }
                let note = answer["note"].as_str().filter(|note| !note.is_empty());
                note.unwrap_or(tr!("Tout est bon."))
                    .clone_into(&mut now.note);
                now.more = serde_json::from_value(answer["fields"].clone()).unwrap_or_default();
                now.checked = true;
            }
        }
    });
}
