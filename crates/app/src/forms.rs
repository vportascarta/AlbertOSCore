//! Pages de réglages décrites par le programme : des groupes de lignes, que
//! `ui/slint/rows.slint` dessine toutes de la même façon.
//!
//! Chaque ligne porte ce qu'elle fait. Un réglage s'enregistre dès qu'il est changé ; s'il en
//! manque un autre pour que l'ensemble tienne, comme le modèle d'un nouveau fournisseur, la
//! page dit ce qui manque et garde ce qui est déjà saisi.

mod assistant;
mod credentials;
mod device;
mod finder;
mod gate;
mod home;
mod lists;
mod memory;
mod modules;
mod people;
mod permissions;
mod phone;
mod place;

use std::cell::RefCell;
use std::rc::Rc;

use albertos_admin::Backend;
use albertos_admin::pass::{Field, Task};
use albertos_core::clock;
use albertos_core::config::{Config, Secret};
use albertos_core::discover::Sort;
use albertos_i18n::tr;
use albertos_ui::{
    FormGroup, FormKind, FormRow, FormTone, IconGlyph, Logic, MainWindow, Section, State,
};
use jiff::Timestamp;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::control::Control;
pub(crate) use crate::entry::Nature;
use crate::view::glyph;
use crate::{dates, shelf};

pub(crate) use assistant::link_model;
pub(crate) use people::show_rescue;

/// Ce que la personne vient de faire sur une ligne.
#[derive(Debug, Clone)]
pub(crate) enum Input {
    /// Texte saisi.
    Text(String),
    /// Rang d'un choix, 1 pour oui, 2 pour un second bouton.
    Number(i32),
    /// Secret effacé.
    Clear,
    /// À saisir sur un téléphone.
    Phone,
    /// À choisir parmi les appareils du réseau.
    Find,
}

/// De quoi agir depuis une ligne.
#[derive(Clone)]
pub(crate) struct Context {
    window: slint::Weak<MainWindow>,
    pub(crate) control: Control,
}

type Act = Rc<dyn Fn(&Context, Input)>;
type Edit = Rc<dyn Fn(&mut Config)>;

/// Contenu d'une ligne, comparable d'une lecture à l'autre.
#[expect(
    clippy::struct_excessive_bools,
    reason = "chacun est un détail sans rapport avec les autres"
)]
#[derive(Debug, Clone, Default, PartialEq)]
struct Shown {
    kind: Kind,
    typed: Nature,
    label: String,
    hint: String,
    value: String,
    placeholder: String,
    options: Vec<String>,
    current: i32,
    on: bool,
    danger: bool,
    busy: bool,
    also: String,
    confirm: String,
    part: f32,
    tone: Tone,
    phone: bool,
    /// Appareils à proposer pour ce champ.
    find: Option<Sort>,
    /// Icône, par son nom.
    icon: String,
    /// Image du magasin, par son nom de fichier ; `on` dit qu'elle est là.
    picture: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Value,
    Text,
    Secret,
    Choice,
    Toggle,
    State,
    Open,
    Button,
    Progress,
    Note,
    Code,
    Picture,
}

/// Couleur d'un état.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Ni bon ni mauvais.
    #[default]
    Neutral,
    /// En ordre.
    Good,
    /// À surveiller.
    Warning,
    /// Un problème.
    Danger,
}

/// Une ligne, et ce qu'elle fait.
pub(crate) struct Row {
    shown: Shown,
    act: Option<Act>,
}

impl Row {
    fn new(kind: Kind, label: impl Into<String>) -> Self {
        Self {
            shown: Shown {
                kind,
                label: label.into(),
                ..Shown::default()
            },
            act: None,
        }
    }

    /// Valeur à lire.
    pub(crate) fn value(label: impl Into<String>, value: impl Into<String>) -> Self {
        let mut row = Self::new(Kind::Value, label);
        row.shown.value = value.into();
        row
    }

    /// État, avec sa couleur.
    pub(crate) fn state(label: impl Into<String>, value: impl Into<String>, tone: Tone) -> Self {
        let mut row = Self::new(Kind::State, label);
        row.shown.value = value.into();
        row.shown.tone = tone;
        row
    }

    /// Texte sur toute la largeur.
    pub(crate) fn note(text: impl Into<String>, tone: Tone) -> Self {
        let mut row = Self::new(Kind::Note, text);
        row.shown.tone = tone;
        row
    }

    /// Le code QR préparé par [`phone::ask`], et ce qu'il permet.
    fn code(link: String, about: impl Into<String>) -> Self {
        let mut row = Self::new(Kind::Code, about);
        row.shown.value = link;
        row
    }

    /// Image `file` du magasin, sur toute la largeur.
    pub(crate) fn picture(control: &Control, file: &str, name: &str) -> Self {
        let mut row = Self::new(Kind::Picture, name);
        file.clone_into(&mut row.shown.picture);
        row.shown.on = shelf::picture(control, file).is_some();
        row
    }

    /// Icône à gauche du nom, sur une ligne qui mène ailleurs.
    pub(crate) fn icon(mut self, name: &str) -> Self {
        name.clone_into(&mut self.shown.icon);
        self
    }

    /// Retire le bouton qui ouvre ce champ sur un téléphone.
    pub(crate) fn here(mut self) -> Self {
        self.shown.phone = false;
        self
    }

    /// Avancement, entre 0 et 1.
    pub(crate) fn progress(label: impl Into<String>, part: f32) -> Self {
        let mut row = Self::new(Kind::Progress, label);
        row.shown.part = part;
        row
    }

    /// Texte à saisir ; `edit` reçoit ce qui est validé, sans espaces autour.
    pub(crate) fn text(
        label: impl Into<String>,
        value: impl Into<String>,
        edit: impl Fn(&mut Config, &str) + 'static,
    ) -> Self {
        let mut row = Self::new(Kind::Text, label);
        row.shown.value = value.into();
        let edit = Rc::new(edit);
        row.act(move |context, input| {
            if let Input::Text(text) = input {
                let (edit, text) = (Rc::clone(&edit), text.trim().to_owned());
                save(context, Rc::new(move |config| edit(config, &text)));
            }
        })
    }

    /// Secret à saisir. Celui qui est enregistré ne se relit pas : on le remplace ou on
    /// l'efface.
    pub(crate) fn secret(
        label: impl Into<String>,
        kept: &Secret,
        edit: impl Fn(&mut Config, Secret) + 'static,
    ) -> Self {
        let mut row = Self::new(Kind::Secret, label);
        row.shown.phone = true;
        row.shown.on = !kept.is_empty();
        if row.shown.on {
            row.shown.placeholder = tr!("Valeur enregistrée").into();
        }
        let edit = Rc::new(edit);
        row.act(move |context, input| {
            let text = match input {
                Input::Text(text) if !text.trim().is_empty() => text.trim().to_owned(),
                Input::Clear => String::new(),
                _ => return,
            };
            let edit = Rc::clone(&edit);
            save(
                context,
                Rc::new(move |config| edit(config, Secret::new(text.clone()))),
            );
        })
    }

    /// Interrupteur.
    pub(crate) fn toggle(
        label: impl Into<String>,
        on: bool,
        edit: impl Fn(&mut Config, bool) + 'static,
    ) -> Self {
        let mut row = Self::new(Kind::Toggle, label);
        row.shown.on = on;
        let edit = Rc::new(edit);
        row.act(move |context, input| {
            if let Input::Number(value) = input {
                let edit = Rc::clone(&edit);
                save(context, Rc::new(move |config| edit(config, value != 0)));
            }
        })
    }

    /// Un choix parmi `options` ; `edit` reçoit son rang.
    pub(crate) fn choice(
        label: impl Into<String>,
        options: Vec<String>,
        current: Option<usize>,
        edit: impl Fn(&mut Config, usize) + 'static,
    ) -> Self {
        let edit = Rc::new(edit);
        Self::pick(label, options, current, move |context, index| {
            let edit = Rc::clone(&edit);
            save(context, Rc::new(move |config| edit(config, index)));
        })
    }

    /// Un choix qui ne règle pas la configuration.
    pub(crate) fn pick(
        label: impl Into<String>,
        options: Vec<String>,
        current: Option<usize>,
        act: impl Fn(&Context, usize) + 'static,
    ) -> Self {
        let mut row = Self::new(Kind::Choice, label);
        row.shown.options = options;
        row.shown.current = current
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1);
        row.act(move |context, input| {
            if let Input::Number(value) = input
                && let Ok(index) = usize::try_from(value)
            {
                act(context, index);
            }
        })
    }

    /// Bouton, à droite de ce qu'il fait.
    pub(crate) fn button(
        label: impl Into<String>,
        button: impl Into<String>,
        act: impl Fn(&Context) + 'static,
    ) -> Self {
        let mut row = Self::new(Kind::Button, label);
        row.shown.value = button.into();
        row.act(move |context, _| act(context))
    }

    /// Ligne qui mène à une autre page.
    pub(crate) fn open(label: impl Into<String>, act: impl Fn(&Context) + 'static) -> Self {
        Self::new(Kind::Open, label).act(move |context, _| act(context))
    }

    /// Remplace ce que fait la ligne.
    pub(crate) fn act(mut self, act: impl Fn(&Context, Input) + 'static) -> Self {
        self.act = Some(Rc::new(act));
        self
    }

    /// Explication sous le nom.
    pub(crate) fn hint(mut self, hint: impl Into<String>) -> Self {
        self.shown.hint = hint.into();
        self
    }

    /// Exemple montré dans un champ vide.
    pub(crate) fn example(mut self, example: impl Into<String>) -> Self {
        if self.shown.placeholder.is_empty() {
            self.shown.placeholder = example.into();
        }
        self
    }

    /// Ce que le champ attend ; le reste est refusé.
    pub(crate) fn typed(mut self, typed: Nature) -> Self {
        self.shown.typed = typed;
        self
    }

    /// Bouton qui cherche `sort` sur le réseau, comme `_home-assistant._tcp`.
    pub(crate) fn find(mut self, sort: &str) -> Self {
        self.shown.find = Sort::parse(sort);
        self
    }

    /// Bouton principal de la page.
    pub(crate) fn main(mut self) -> Self {
        self.shown.on = true;
        self
    }

    /// Bouton qui supprime, après la question `confirm` s'il y en a une.
    pub(crate) fn danger(mut self, confirm: impl Into<String>) -> Self {
        self.shown.danger = true;
        self.shown.confirm = confirm.into();
        self
    }

    /// Second bouton, à gauche du premier : il rend [`Input::Number`] de 2.
    pub(crate) fn also(mut self, button: impl Into<String>) -> Self {
        self.shown.also = button.into();
        self
    }

    /// Vrai tant que ce que fait la ligne est en cours.
    pub(crate) fn busy(mut self, busy: bool) -> Self {
        self.shown.busy = busy;
        self
    }

    /// État montré au bout d'une ligne qui mène ailleurs.
    pub(crate) fn status(mut self, value: impl Into<String>, tone: Tone) -> Self {
        self.shown.value = value.into();
        self.shown.tone = tone;
        self
    }
}

impl Shown {
    fn row(&self) -> FormRow {
        let options = self.options.iter().map(SharedString::from);
        FormRow {
            kind: match self.kind {
                Kind::Value => FormKind::Value,
                Kind::Text => FormKind::Text,
                Kind::Secret => FormKind::Secret,
                Kind::Choice => FormKind::Choice,
                Kind::Toggle => FormKind::Toggle,
                Kind::State => FormKind::State,
                Kind::Open => FormKind::Open,
                Kind::Button => FormKind::Button,
                Kind::Progress => FormKind::Progress,
                Kind::Note => FormKind::Note,
                Kind::Code => FormKind::Code,
                Kind::Picture => FormKind::Picture,
            },
            entry: self.typed.kind(),
            decimal: self.typed.digits().decimal,
            negative: self.typed.digits().negative,
            label: self.label.as_str().into(),
            hint: self.hint.as_str().into(),
            value: self.value.as_str().into(),
            placeholder: self.placeholder.as_str().into(),
            options: ModelRc::from(Rc::new(options.collect::<VecModel<_>>())),
            current: self.current,
            on: self.on,
            danger: self.danger,
            busy: self.busy,
            also: self.also.as_str().into(),
            confirm: self.confirm.as_str().into(),
            part: self.part,
            tone: tone(self.tone),
            phone: self.phone,
            find: self.find.is_some(),
            glyph: if self.icon.is_empty() {
                IconGlyph::default()
            } else {
                glyph(&self.icon)
            },
            drawn: !self.icon.is_empty(),
            picture: shelf::shown(&self.picture),
        }
    }

    fn is_typed(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Secret)
    }
}

/// Couleur d'un état, telle que l'écran la connaît.
pub(crate) fn tone(tone: Tone) -> FormTone {
    match tone {
        Tone::Neutral => FormTone::Neutral,
        Tone::Good => FormTone::Good,
        Tone::Warning => FormTone::Warning,
        Tone::Danger => FormTone::Danger,
    }
}

/// Un groupe de lignes.
pub(crate) struct Group {
    title: String,
    about: String,
    advanced: bool,
    rows: Vec<Row>,
}

impl Group {
    /// Groupe nommé.
    pub(crate) fn new(title: impl Into<String>, rows: Vec<Row>) -> Self {
        Self {
            title: title.into(),
            about: String::new(),
            advanced: false,
            rows,
        }
    }

    /// Explication sous le nom.
    pub(crate) fn about(mut self, about: impl Into<String>) -> Self {
        self.about = about.into();
        self
    }

    /// Replié sous « Avancé ».
    pub(crate) fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }
}

/// Ce qu'un groupe montre : son nom, son explication, sa place et ses lignes.
type Drawn = (String, String, bool, Vec<Shown>);

/// La page ouverte.
#[derive(Default)]
struct Open {
    section: Option<Section>,
    /// Ce qui est ouvert dans la page, comme un module puis une de ses listes.
    inside: Vec<String>,
    /// Changements refusés faute d'un autre, à reprendre avec lui.
    edits: Vec<Edit>,
    message: String,
    acts: Vec<Vec<Option<Act>>>,
    drawn: Vec<Drawn>,
    /// Vrai si un champ vient d'être validé : il doit se relire.
    stale: bool,
    /// Champ attendu d'un téléphone : son code QR prend la place de la page.
    phone: Option<phone::Phone>,
    /// Appareils proposés pour un champ, à la place de la page.
    finder: Option<finder::Finder>,
    /// Geste qui attend le code d'administration, à la place de la page lui aussi.
    gate: Option<gate::Gate>,
}

thread_local! {
    static OPEN: RefCell<Open> = RefCell::default();
}

/// Ce qui est ouvert dans la page.
pub(crate) fn inside() -> Vec<String> {
    OPEN.with_borrow(|open| open.inside.clone())
}

/// Ouvre `path` dans la page, et abandonne ce qui attendait.
pub(crate) fn enter(context: &Context, path: Vec<String>) {
    OPEN.with_borrow_mut(|open| {
        open.inside = path;
        open.edits.clear();
        open.message.clear();
        open.stale = true;
    });
    context.redraw();
}

/// Configuration, avec les changements en attente.
fn draft(control: &Control) -> Config {
    let mut config = control.config();
    let edits = OPEN.with_borrow(|open| open.edits.clone());
    for edit in edits {
        edit(&mut config);
    }
    config
}

/// Enregistre un changement, avec ceux qui l'attendaient.
fn save(context: &Context, edit: Edit) {
    OPEN.with_borrow_mut(|open| {
        open.edits.push(edit);
        open.stale = true;
    });
    let config = draft(&context.control);
    // Un fournisseur à moitié réglé ne remplace pas celui qui marche.
    let result = assistant::complete(&config).and_then(|()| context.control.save(config));
    OPEN.with_borrow_mut(|open| match result {
        Ok(()) => {
            open.edits.clear();
            open.message.clear();
        }
        Err(error) => {
            open.message = tr!("Pas encore enregistré : {reason}", reason = error.message());
        }
    });
    context.redraw();
}

impl Context {
    pub(crate) fn redraw(&self) {
        if let Some(window) = self.window.upgrade() {
            show(&window, &self.control);
        }
    }

    pub(crate) fn window(&self) -> Option<MainWindow> {
        self.window.upgrade()
    }

    /// Montre un échec, puis la page.
    pub(crate) fn report(&self, result: Result<(), albertos_core::Error>) {
        if let Err(error) = result {
            self.control.report(&error);
        }
        self.redraw();
    }
}

/// Relie les lignes à ce qu'elles font.
pub fn connect(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    let context = Context {
        window: window.as_weak(),
        control: control.clone(),
    };
    logic.on_form({
        let context = context.clone();
        move |group, row, text, value| {
            let act = OPEN.with_borrow(|open| {
                let group = open.acts.get(usize::try_from(group).ok()?)?;
                group.get(usize::try_from(row).ok()?)?.clone()
            });
            let typed = OPEN.with_borrow(|open| {
                let row = usize::try_from(row).ok()?;
                let group = open.drawn.get(usize::try_from(group).ok()?)?;
                Some(group.3.get(row)?.is_typed())
            });
            let input = match (typed, value) {
                (Some(true), -1) => Input::Clear,
                (Some(true), -2) => Input::Phone,
                (Some(true), -3) => Input::Find,
                (Some(true), _) => Input::Text(text.into()),
                _ => Input::Number(value),
            };
            let Some(act) = act else { return };
            let place = (usize::try_from(group), usize::try_from(row));
            let (Ok(group), Ok(row)) = place else { return };
            match input {
                Input::Phone => by_phone(&context, group, row, act),
                Input::Find => by_search(&context, group, row, act),
                Input::Text(text) => type_in(&context, group, row, &act, &text),
                input => act(&context, input),
            }
        }
    });
    logic.on_open_module({
        let context = context.clone();
        move |index| {
            if let Ok(index) = usize::try_from(index) {
                modules::pick(&context, index);
            }
        }
    });
    logic.on_leave_form(move || {
        if gate::close() || finder::close() || phone::close(&context.control) {
            return context.redraw();
        }
        let mut path = inside();
        // D'un élément de liste, on revient à son module ; sinon, à la page.
        let kept = usize::from(path.len() > 1);
        path.truncate(kept);
        lists::close();
        enter(&context, path);
    });
}

/// Donne à `act` ce qui est saisi dans un champ, s'il convient à sa nature.
fn type_in(context: &Context, group: usize, row: usize, act: &Act, text: &str) {
    let typed = OPEN.with_borrow(|open| Some(open.drawn.get(group)?.3.get(row)?.typed));
    if let Some(text) = typed.unwrap_or_default().read(text) {
        act(context, Input::Text(text));
    } else {
        context.report(Err(albertos_core::Error::config(tr!(
            "« {text} » ne convient pas à ce champ",
            text
        ))));
    }
}

/// Fait remplir un champ depuis un téléphone ; `act` reçoit le texte comme s'il était tapé ici.
fn by_phone(context: &Context, group: usize, row: usize, act: Act) {
    let field = OPEN.with_borrow(|open| {
        let shown = open.drawn.get(group)?.3.get(row)?;
        Some(Field {
            label: shown.label.clone(),
            hint: shown.hint.clone(),
            secret: shown.kind == Kind::Secret,
            kind: shown.typed.name(),
            digits: shown.typed.digits(),
            optional: false,
        })
    });
    let Some(field) = field else { return };
    let task = Task {
        title: field.label.clone(),
        about: String::new(),
        fields: vec![field],
        connect: None,
    };
    phone::ask(context, task, move |context, answers| {
        if let Some(answer) = answers.first() {
            type_in(context, group, row, &act, answer.reveal());
        }
    });
}

/// Fait choisir l'adresse d'un champ parmi les appareils du réseau.
fn by_search(context: &Context, group: usize, row: usize, act: Act) {
    let field = OPEN.with_borrow(|open| {
        let shown = open.drawn.get(group)?.3.get(row)?;
        Some((shown.label.clone(), shown.find.clone()?))
    });
    if let Some((label, sort)) = field {
        finder::ask(context, label, sort, act);
    }
}

/// Oublie la page ouverte et ce qui y attendait : quelqu'un d'autre arrive.
pub(crate) fn close(window: &MainWindow, control: &Control) {
    phone::close(control);
    gate::forget();
    people::forget();
    credentials::forget();
    OPEN.take();
    window.global::<State>().set_form(ModelRc::default());
}

/// Ouvre une page de réglages.
pub fn open(window: &MainWindow, control: &Control, section: Section) {
    phone::close(control);
    gate::forget();
    OPEN.with_borrow_mut(|open| {
        *open = Open {
            section: Some(section),
            stale: true,
            ..Open::default()
        };
    });
    match section {
        Section::Store | Section::Modules => shelf::search(control),
        Section::Hardware => device::look(control),
        _ => {}
    }
    show(window, control);
}

/// Relit la page ouverte ; à appeler chaque seconde.
pub fn refresh(window: &MainWindow, control: &Control) {
    show(window, control);
}

/// Lignes de la page `section`, et le nom de ce qui y est ouvert.
fn build(window: &MainWindow, control: &Control, section: Section) -> (Vec<Group>, String) {
    let (mut groups, title) = content(window, control, section);
    // Le nom de ce qui est ouvert est déjà en haut de la page, sauf à côté d'une liste.
    if section != Section::Modules {
        for group in &mut groups {
            if group.title == title {
                group.title.clear();
            }
        }
    }
    (groups, title)
}

fn content(window: &MainWindow, control: &Control, section: Section) -> (Vec<Group>, String) {
    // Fermée depuis, elle ne montre plus rien à qui n'y a pas droit.
    if !crate::profile::admits(section, &control.who()) {
        return (Vec::new(), String::new());
    }
    let over = gate::page(control.left_open()).or_else(finder::page);
    if let Some(page) = over.or_else(|| phone::page(control)) {
        return page;
    }
    let config = draft(control);
    let os = window.global::<State>().get_os();
    match section {
        Section::Start => (home::page(window, control), String::new()),
        Section::Model => (assistant::model(control, &config), String::new()),
        Section::Voice => (assistant::servers(&config), String::new()),
        Section::Screen => (device::sizes(window, &config), String::new()),
        Section::Files => (device::files(control, &config, os), String::new()),
        Section::Online => (device::online(&config), String::new()),
        Section::Update => (device::source(&config), String::new()),
        Section::About => (device::erase(os), String::new()),
        Section::Access if !config.welcomed => (people::finish(control), String::new()),
        Section::Access => {
            let locked = control.is_locked() && !control.left_open();
            (device::access(&config, os, locked), String::new())
        }
        Section::Tasks => (device::tasks(control), String::new()),
        Section::Journal => device::journal(control),
        Section::Hardware => (device::hardware(), String::new()),
        Section::Modules => modules::modules(window, control, &config),
        Section::Permissions => (permissions::page(control, &config), String::new()),
        Section::Credentials => credentials::page(control, &config),
        Section::Profiles => people::page(control, &config),
        Section::Memory => memory::page(control, &config),
        Section::Place => (place::page(&config), String::new()),
        Section::Store => modules::store(control, &config, os),
        _ => (Vec::new(), String::new()),
    }
}

fn show(window: &MainWindow, control: &Control) {
    if phone::follow(window, control) {
        return;
    }
    let Some(section) = OPEN.with_borrow(|open| open.section) else {
        return;
    };
    let (groups, title) = build(window, control, section);
    let state = window.global::<State>();
    let (message, redraw) =
        OPEN.with_borrow_mut(|open| (open.message.clone(), std::mem::take(&mut open.stale)));
    if state.get_form_message() != message {
        state.set_form_message(message.into());
    }
    if state.get_form_inside() != title {
        state.set_form_inside(title.into());
    }
    let mut acts = Vec::new();
    let mut drawn: Vec<Drawn> = Vec::new();
    for group in groups {
        let (shown, own) = group
            .rows
            .into_iter()
            .map(|row| (row.shown, row.act))
            .unzip();
        drawn.push((group.title, group.about, group.advanced, shown));
        acts.push(own);
    }
    let before = OPEN.with_borrow_mut(|open| {
        open.acts = acts;
        std::mem::replace(&mut open.drawn, drawn.clone())
    });
    if !redraw && before == drawn {
        return;
    }
    let folded: Vec<&str> = drawn
        .iter()
        .filter(|(_, _, advanced, _)| *advanced)
        .map(|(title, ..)| title.as_str())
        .collect();
    state.set_form_advanced(folded.join(", ").into());
    if !redraw && patch(&state.get_form(), &before, &drawn) {
        return;
    }
    let groups = drawn
        .iter()
        .map(|(title, about, advanced, rows)| FormGroup {
            title: title.as_str().into(),
            about: about.as_str().into(),
            advanced: *advanced,
            rows: ModelRc::from(Rc::new(
                rows.iter().map(Shown::row).collect::<VecModel<_>>(),
            )),
        });
    state.set_form(ModelRc::from(Rc::new(groups.collect::<VecModel<_>>())));
}

/// Change seulement les lignes qui ont changé : redessiner toute la page fermerait une liste
/// ouverte. Rend faux si la page n'a plus la même forme.
fn patch(form: &ModelRc<FormGroup>, before: &[Drawn], after: &[Drawn]) -> bool {
    let same = before.len() == after.len()
        && form.row_count() == after.len()
        && before.iter().zip(after).all(|(old, new)| {
            old.0 == new.0
                && old.1 == new.1
                && old.2 == new.2
                && old.3.len() == new.3.len()
                // Un champ garde ce qu'on y a tapé : il ne suit pas une valeur changée ailleurs.
                && old.3.iter().zip(&new.3).all(|(old, new)| {
                    old == new || old.kind == new.kind && !new.is_typed()
                })
        });
    if !same {
        return false;
    }
    for (index, (old, new)) in before.iter().zip(after).enumerate() {
        let Some(group) = form.row_data(index) else {
            return false;
        };
        for (place, (old, new)) in old.3.iter().zip(&new.3).enumerate() {
            if old != new {
                group.rows.set_row_data(place, new.row());
            }
        }
    }
    true
}

/// Moment, en millisecondes depuis 1970, vu de maintenant.
pub(crate) fn when(time: u64) -> String {
    let now = clock::now();
    let then = i64::try_from(time)
        .ok()
        .and_then(|time| Timestamp::from_millisecond(time).ok());
    then.map_or_else(String::new, |then| {
        dates::moment(&then.to_zoned_datetime(now.time_zone().clone()), &now)
    })
}

/// Rang de `value` dans `known`.
fn rank<T: PartialEq>(known: &[T], value: &T) -> Option<usize> {
    known.iter().position(|other| other == value)
}
