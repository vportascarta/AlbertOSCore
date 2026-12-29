//! Ce que la démonstration sait demander, et ce qui doit en sortir.

use albertos_core::widget::Widget;

/// Une demande, les outils qu'elle déclenche et la réponse du faux modèle.
#[derive(Debug, Clone, Copy)]
pub struct Case {
    /// Ce qui est montré ou éprouvé.
    pub about: &'static str,
    /// Demande, dite ou écrite.
    pub ask: &'static str,
    /// Outils appelés l'un après l'autre, avec leurs arguments.
    pub tools: &'static [(&'static str, &'static str)],
    /// Réponse finale.
    pub reply: &'static str,
    /// Issue attendue.
    pub expect: Expect,
}

/// Issue attendue d'une demande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// Une réponse, avec ces widgets dans l'ordre.
    Widgets(&'static [&'static str]),
    /// Une réponse qui suit l'échec de l'outil.
    ToolFailure,
    /// Aucune réponse : un message d'erreur s'affiche.
    Failure,
}

const DEMO: &str = "{}";
const RECIPE: &str = r#"{"title":"Crêpes, pour quatre","columns":["Ingrédient","Quantité"],"rows":[["Farine","250 g"],["Œufs","3"],["Lait","500 ml"],["Beurre fondu","50 g"]],"body":"Mélange, laisse reposer 30 minutes, puis cuis une minute de chaque côté."}"#;

/// Ce que la tâche programmée demande au modèle, une fois son heure venue.
pub const BACKGROUND: [Case; 3] = [
    Case {
        about: "tâche en arrière-plan",
        ask: "Fais le tour de la maison et signale ce qui cloche.",
        tools: &[("demo__pieces", DEMO)],
        reply: "Le sous-sol est humide : pense à démarrer le déshumidificateur.",
        expect: Expect::Widgets(&["table"]),
    },
    Case {
        about: "courriel utile",
        ask: "Contrat à signer",
        tools: &[],
        reply: "Nadia attend ta signature avant vendredi midi.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "publicité",
        ask: "Soldes de janvier",
        tools: &[],
        reply: "RIEN",
        expect: Expect::Widgets(&[]),
    },
];

impl Case {
    /// Vrai si la conversation attend ensuite un toucher à l'écran.
    pub fn waits(&self) -> bool {
        self.tools.iter().any(|(name, _)| *name == "demo__porte")
    }
}

/// Demandes de la démonstration, dans l'ordre de la vérification.
pub const CASES: [Case; 22] = [
    Case {
        about: "valeur et courbe",
        ask: "Quel temps fait-il ce matin ?",
        tools: &[("demo__meteo", DEMO)],
        reply: "Il fait moins trois à Québec, avec quelques nuages. Ça montera à deux degrés vers quinze heures.",
        expect: Expect::Widgets(&["kpi", "chart"]),
    },
    Case {
        about: "tons et barres",
        ask: "On a consommé combien cette semaine ?",
        tools: &[("demo__energie", DEMO)],
        reply: "Cent un kilowattheures, huit pour cent de moins que la semaine dernière. Pense à reporter le lave-vaisselle après la pointe.",
        expect: Expect::Widgets(&["kpi", "kpi", "kpi", "chart"]),
    },
    Case {
        about: "tableau",
        ask: "Quelle température dans les pièces ?",
        tools: &[("demo__pieces", DEMO)],
        reply: "Tout va bien, sauf le sous-sol : il est frais et un peu humide.",
        expect: Expect::Widgets(&["table"]),
    },
    Case {
        about: "chronologie",
        ask: "Qu’est-ce que j’ai aujourd’hui ?",
        tools: &[("demo__agenda", DEMO)],
        reply: "Le dentiste à neuf heures trente, un dîner avec Camille, puis le hockey de Léo à dix-huit heures.",
        expect: Expect::Widgets(&["timeline"]),
    },
    Case {
        about: "image",
        ask: "Qui est à la porte ?",
        tools: &[("demo__camera", DEMO)],
        reply: "Quelqu’un en manteau rouge attend avec un colis.",
        expect: Expect::Widgets(&["image"]),
    },
    Case {
        about: "carte d'une pièce",
        ask: "Allume le salon.",
        tools: &[("demo__lumieres", DEMO)],
        reply: "C’est allumé.",
        expect: Expect::Widgets(&["controls"]),
    },
    Case {
        about: "icônes et curseurs",
        ask: "Mets de l’ambiance.",
        tools: &[("demo__ambiance", DEMO)],
        reply: "La musique joue, et le salon est tamisé.",
        expect: Expect::Widgets(&["controls"]),
    },
    Case {
        about: "confirmation",
        ask: "Déverrouille la porte d’entrée.",
        tools: &[("demo__porte", DEMO)],
        reply: "Touche le bouton à l’écran pour confirmer.",
        expect: Expect::Widgets(&["actions"]),
    },
    Case {
        about: "carte du modèle",
        ask: "Donne-moi une recette de crêpes.",
        tools: &[("show_card", RECIPE)],
        reply: "Voici de quoi faire des crêpes pour quatre. Laisse reposer la pâte une demi-heure.",
        expect: Expect::Widgets(&["table", "text"]),
    },
    Case {
        about: "outil sans widget",
        ask: "Quelle heure est-il ?",
        tools: &[("current_time", DEMO)],
        reply: "L’heure est affichée en haut à gauche, et elle est juste.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "réponse sans outil",
        ask: "Raconte-moi une blague.",
        tools: &[],
        reply: "Pourquoi les plongeurs plongent-ils en arrière ? Parce que sinon, ils tombent dans le bateau.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "réponse longue",
        ask: "Explique-moi comment tu fonctionnes.",
        tools: &[],
        reply: "J’écoute quand tu touches Parler ou que tu dis mon nom. Ta phrase est transcrite sur ton réseau, puis un modèle de langage décide quoi faire. Il peut appeler les outils de tes modules, et leurs widgets s’affichent dans la conversation. Je lis la réponse à voix haute pendant qu’elle s’écrit. Les actions sensibles demandent toujours ton accord à l’écran.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "deux outils de suite",
        ask: "Prépare-moi pour partir.",
        tools: &[("demo__meteo", DEMO), ("demo__agenda", DEMO)],
        reply: "Il fait moins trois, prends ta tuque. Pars à neuf heures cinq pour le dentiste.",
        expect: Expect::Widgets(&["kpi", "chart", "timeline"]),
    },
    Case {
        about: "outil lent",
        ask: "Fais un diagnostic de la maison.",
        tools: &[("demo__lent", DEMO)],
        reply: "Quatorze appareils répondent. Il faudra changer le filtre de la ventilation bientôt.",
        expect: Expect::Widgets(&["text"]),
    },
    Case {
        about: "tous les widgets",
        ask: "Montre-moi tout ce que tu sais afficher.",
        tools: &[("demo__tout", DEMO)],
        reply: "Voilà : valeurs, graphiques, tableau, chronologie, texte, boutons, réglages et image.",
        expect: Expect::Widgets(&[
            "kpi", "kpi", "kpi", "kpi", "chart", "chart", "table", "timeline", "text", "actions",
            "controls", "controls", "image",
        ]),
    },
    Case {
        about: "outil en échec",
        ask: "Lance l’aspirateur.",
        tools: &[("demo__panne", DEMO)],
        reply: "Je n’y arrive pas : l’aspirateur est coincé sous le canapé.",
        expect: Expect::ToolFailure,
    },
    Case {
        about: "widget mal formé",
        ask: "Affiche un graphique cassé.",
        tools: &[("demo__incoherent", DEMO)],
        reply: "Le graphique reçu était mal formé, je ne l’ai pas affiché.",
        expect: Expect::ToolFailure,
    },
    Case {
        about: "modèle en panne",
        ask: "Simule une panne du modèle.",
        tools: &[],
        reply: "",
        expect: Expect::Failure,
    },
    Case {
        about: "minuteur",
        ask: "Mets dix minutes pour les pâtes.",
        tools: &[("set_timer", r#"{"minutes":10,"label":"Pâtes"}"#)],
        reply: "C’est parti pour dix minutes.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "rappel",
        ask: "Rappelle-moi de sortir les poubelles demain à sept heures.",
        tools: &[(
            "set_reminder",
            r#"{"text":"Sortir les poubelles","day":"tomorrow","time":"07:00"}"#,
        )],
        reply: "Je te le rappelle demain à sept heures.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "tâche programmée",
        ask: "Vérifie la maison toutes les heures.",
        tools: &[(
            "schedule_task",
            r#"{"name":"Vérifier la maison","request":"Fais le tour de la maison et signale ce qui cloche.","every_minutes":60}"#,
        )],
        reply: "Je vérifie toutes les heures, et je te préviens seulement s’il y a quelque chose à faire.",
        expect: Expect::Widgets(&[]),
    },
    Case {
        about: "mémoire",
        ask: "Retiens que les poubelles passent le mardi.",
        tools: &[(
            "edit_memory",
            r#"{"action":"add","text":"Les poubelles passent le mardi."}"#,
        )],
        reply: "C’est retenu : les poubelles passent le mardi.",
        expect: Expect::Widgets(&["text"]),
    },
];

/// Réponse à une demande que la démonstration ne connaît pas.
pub const UNKNOWN: &str = "Je suis une démonstration. Demande-moi la météo, mon programme, qui est à la porte, ou de tout te montrer.";

/// Retrouve une demande, à la ponctuation et à la casse près.
pub fn find(text: &str) -> Option<&'static Case> {
    let key = |text: &str| -> String {
        text.chars()
            .filter(|letter| letter.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let wanted = key(text);
    CASES
        .iter()
        .chain(&BACKGROUND)
        .find(|case| key(case.ask) == wanted)
        // Une analyse entoure le texte de la notification de sa consigne.
        .or_else(|| {
            let quoted = text.contains("<notification");
            BACKGROUND
                .iter()
                .find(|case| quoted && wanted.contains(&key(case.ask)))
        })
}

/// Nom d'un widget dans le contrat des modules.
pub const fn kind(widget: &Widget) -> &'static str {
    match widget {
        Widget::Kpi { .. } => "kpi",
        Widget::Chart { .. } => "chart",
        Widget::Table { .. } => "table",
        Widget::Timeline { .. } => "timeline",
        Widget::Text { .. } => "text",
        Widget::Actions { .. } => "actions",
        Widget::Controls { .. } => "controls",
        Widget::Image { .. } => "image",
    }
}
