//! Modèle de l'assistant, et serveurs de la voix.

use albertos_core::Error;
use std::sync::{Mutex, PoisonError};

use albertos_admin::Backend;
use albertos_core::attachment::Reads;
use albertos_core::config::{Config, Llm, LlmKind, Secret, Slot, Speech, SpeechKind, is_local};
use albertos_host::Asking;
use albertos_i18n::tr;

use super::credentials::connect;
use super::{Group, Nature, Row, Tone, rank};
use crate::control::Control;
use crate::home::is_unset;
use crate::system;

/// Fournisseur proposé, avec ses réglages de départ.
struct Provider {
    name: &'static str,
    kind: LlmKind,
    url: &'static str,
    model: &'static str,
    /// Vrai s'il demande une clé.
    key: bool,
    /// Vrai si son adresse se saisit.
    address: bool,
}

const OLLAMA: usize = 0;
const OPENROUTER: usize = 3;
const OTHER: usize = 5;

/// Les mêmes que dans l'administration : `PROVIDERS` de `settings.js`.
const PROVIDERS: [Provider; 6] = [
    Provider {
        name: "Ollama",
        kind: LlmKind::OpenAi,
        url: "http://localhost:11434/v1",
        model: "qwen3:8b",
        key: false,
        address: true,
    },
    Provider {
        name: "Claude",
        kind: LlmKind::Claude,
        url: "",
        model: "claude-opus-5-6",
        key: true,
        address: false,
    },
    Provider {
        name: "OpenAI",
        kind: LlmKind::OpenAi,
        url: "https://api.openai.com/v1",
        model: "",
        key: true,
        address: false,
    },
    Provider {
        name: "OpenRouter",
        kind: LlmKind::OpenAi,
        url: "https://openrouter.ai/api/v1",
        model: "",
        key: true,
        address: false,
    },
    Provider {
        name: "Gemini",
        kind: LlmKind::OpenAi,
        url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "",
        key: true,
        address: false,
    },
    Provider {
        name: "",
        kind: LlmKind::OpenAi,
        url: "",
        model: "",
        key: true,
        address: true,
    },
];

/// Modèles proposés chez `OpenRouter`, du moins cher au plus cher. « latest » suit les nouvelles
/// versions. Les mêmes que dans l'administration : `CHOICES` de `settings.js`.
const CHOICES: [(&str, &str); 5] = [
    ("~anthropic/claude-haiku-latest", "Claude Haiku"),
    ("~openai/gpt-luna-latest", "GPT Luna"),
    ("~google/gemini-flash-latest", "Gemini Flash"),
    ("~anthropic/claude-sonnet-latest", "Claude Sonnet"),
    ("~openai/gpt-sol-latest", "GPT Sol"),
];
/// Où créer un compte `OpenRouter`.
const SIGN_UP: &str = "https://openrouter.ai/sign-up";

/// Donne à `llm` la clé obtenue en se connectant à `OpenRouter`. Le modèle déjà choisi reste.
pub(crate) fn link_model(llm: &mut Llm, key: Secret) {
    if provider(llm) != OPENROUTER {
        *llm = fresh(OPENROUTER);
    }
    if llm.model.is_empty() {
        CHOICES[0].0.clone_into(&mut llm.model);
    }
    llm.api_key = key;
}

/// Noms sous lesquels ces serveurs s'annoncent, quand ils le font.
const OLLAMA_SERVICE: &str = "_ollama._tcp";
const WYOMING: &str = "_wyoming._tcp";

fn provider(llm: &Llm) -> usize {
    if llm.kind == LlmKind::Claude {
        return 1;
    }
    let url = llm.url.trim_end_matches('/');
    let known = PROVIDERS
        .iter()
        .position(|preset| preset.key && !preset.url.is_empty() && preset.url == url);
    known.unwrap_or_else(|| {
        let ollama = url.ends_with(":11434") || url.contains(":11434/");
        if ollama { OLLAMA } else { OTHER }
    })
}

/// Vrai si ce modèle est hors de la maison.
fn online(llm: &Llm) -> bool {
    llm.kind == LlmKind::Claude && llm.url.is_empty() || !is_local(&llm.url)
}

fn fresh(index: usize) -> Llm {
    let preset = &PROVIDERS[index.min(OTHER)];
    Llm {
        kind: preset.kind,
        url: preset.url.to_owned(),
        model: preset.model.to_owned(),
        api_key: Secret::default(),
        ..Llm::default()
    }
}

/// Vérifie que chaque modèle a de quoi répondre.
///
/// # Errors
///
/// Échoue avec ce qui manque.
pub(super) fn complete(config: &Config) -> Result<(), Error> {
    let slots = [Slot::Main, Slot::Fallback, Slot::Images];
    for llm in slots.map(|slot| slot.of(config)).into_iter().flatten() {
        let preset = &PROVIDERS[provider(llm)];
        if llm.model.is_empty() {
            return Err(Error::config(tr!("indique le modèle")));
        }
        // Un serveur de la maison peut n'en demander aucune.
        if preset.key && !preset.address && llm.api_key.is_empty() {
            return Err(Error::config(tr!("indique la clé d’API")));
        }
    }
    Ok(())
}

/// Lignes d'un modèle ; `slot` le désigne dans la configuration.
fn service(
    control: &Control,
    llm: &Llm,
    slot: fn(&mut Config) -> &mut Llm,
    place: Slot,
) -> Vec<Row> {
    let index = provider(llm);
    let preset = &PROVIDERS[index];
    let names = PROVIDERS.iter().enumerate().map(|(index, preset)| {
        if index == OLLAMA {
            tr!("Ollama (local)").to_owned()
        } else if index == OTHER {
            tr!("Autre service compatible OpenAI").to_owned()
        } else {
            preset.name.to_owned()
        }
    });
    let mut rows = vec![Row::choice(
        tr!("Fournisseur"),
        names.collect(),
        Some(index),
        // La clé d'un service ne doit pas partir chez un autre.
        move |config, index| *slot(config) = fresh(index),
    )];
    if preset.address {
        rows.push(
            Row::text(tr!("Adresse"), llm.url.as_str(), move |config, text| {
                let llm = slot(config);
                if llm.url != text {
                    text.clone_into(&mut llm.url);
                    llm.api_key = Secret::default();
                    llm.files = false;
                }
            })
            .example("http://serveur:11434/v1")
            .typed(Nature::Address)
            .find(OLLAMA_SERVICE),
        );
    }
    let mut model = Row::text(tr!("Modèle"), llm.model.as_str(), move |config, text| {
        text.clone_into(&mut slot(config).model);
    });
    if index == OLLAMA {
        model = model
            .hint(tr!(
                "Il doit savoir appeler des outils et être déjà téléchargé dans Ollama."
            ))
            .example("qwen3:8b");
    }
    rows.push(model);
    if preset.key {
        rows.push(
            Row::secret(tr!("Clé d’API"), &llm.api_key, move |config, key| {
                slot(config).api_key = key;
            })
            .hint(tr!(
                "Longue à taper : colle-la plutôt depuis l’administration."
            )),
        );
    }
    rows.extend(abilities(control, slot, llm, place));
    if preset.key && !preset.address {
        rows.push(Row::note(
            tr!(
                "Tes demandes et les réponses des applications partiront vers ce service en ligne."
            ),
            Tone::Neutral,
        ));
    }
    rows
}

/// Ce que l'on peut dire d'un modèle à la main, dans l'ordre de la liste.
const ABILITIES: [Option<Reads>; 5] = [
    None,
    Some(Reads {
        image: false,
        document: false,
        sound: false,
    }),
    Some(Reads {
        image: true,
        document: false,
        sound: false,
    }),
    Some(Reads {
        image: true,
        document: true,
        sound: false,
    }),
    Some(Reads {
        image: true,
        document: true,
        sound: true,
    }),
];

/// Ce que lit un modèle, en mots.
fn named(reads: Reads) -> String {
    let all = [
        (true, tr!("texte")),
        (reads.image, tr!("images")),
        (reads.document, tr!("documents PDF")),
        (reads.sound, tr!("sons")),
    ];
    let known = all.iter().filter(|(on, _)| *on).map(|(_, name)| *name);
    known.collect::<Vec<_>>().join(", ")
}

/// Ce que le modèle lit, ce qu'on peut lui confier, et de quoi l'essayer.
fn abilities(
    control: &Control,
    slot: fn(&mut Config) -> &mut Llm,
    llm: &Llm,
    place: Slot,
) -> Vec<Row> {
    let known = ABILITIES.iter().position(|reads| *reads == llm.reads);
    let told = control.reads().get(&place).copied().unwrap_or_default();
    let mut names = vec![
        tr!("Demandé au service").to_owned(),
        tr!("Texte seulement").to_owned(),
        tr!("Texte et images").to_owned(),
        tr!("Texte, images et documents").to_owned(),
        tr!("Tout, sons compris").to_owned(),
    ];
    if known.is_none() {
        names.push(named(told));
    }
    let current = known.unwrap_or(ABILITIES.len());
    let mut rows = vec![
        Row::choice(
            tr!("Ce qu’il sait lire"),
            names,
            Some(current),
            move |config, index| {
                if let Some(reads) = ABILITIES.get(index) {
                    slot(config).reads = *reads;
                }
            },
        )
        .hint(tr!("En ce moment : {list}.", list = named(told))),
        Row::button(tr!("Essayer avec des fichiers connus"), tr!("Essayer"), move |context| {
            let control = context.control.clone();
            tokio::spawn(async move {
                let result = control.try_model(place).await;
                TRIED
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replace((place, result.map_err(|error| error.message().to_owned())));
            });
        })
        .hint(tr!(
            "Une image et un PDF d’AlbertOS, où un nombre est écrit. Le résultat remplace le choix ci-dessus."
        )),
    ];
    let tried = TRIED.lock().unwrap_or_else(PoisonError::into_inner);
    match tried.as_ref() {
        Some((of, Ok(message))) if *of == place => {
            rows.push(Row::note(message.as_str(), Tone::Good));
        }
        Some((of, Err(message))) if *of == place => {
            rows.push(Row::note(message.as_str(), Tone::Danger));
        }
        _ => {}
    }
    if online(llm) {
        rows.push(
            Row::toggle(tr!("Lui envoyer les pièces jointes"), llm.files, move |config, on| {
                slot(config).files = on;
            })
            .hint(tr!(
                "Photos, documents et images des applications sortent alors de la maison. Éteint, rien n’en part, pas même leur description."
            )),
        );
    }
    rows
}

/// Dernier essai d'un modèle, et ce qu'il a donné.
static TRIED: Mutex<Option<(Slot, Result<String, String>)>> = Mutex::new(None);

/// Ce qui sert en ce moment, et la connexion à `OpenRouter` : de quoi commencer sans rien
/// connaître. Les autres services se règlent sous « Avancé ».
fn simple(llm: &Llm) -> Group {
    let linked = provider(llm) == OPENROUTER && !llm.api_key.is_empty();
    let name = match PROVIDERS[provider(llm)].name {
        "" => tr!("Autre service"),
        name => name,
    };
    let os = system::mode() == albertos_admin::device::Mode::Os;
    let ready = !is_unset(llm, os);
    let state = if ready { name } else { tr!("Rien de choisi") };
    let tone = if ready { Tone::Good } else { Tone::Warning };
    let mut rows = vec![Row::state(tr!("En ce moment"), state, tone)];
    if linked {
        let known = CHOICES.iter().position(|(id, _)| *id == llm.model);
        let mut names: Vec<String> = CHOICES.map(|(_, name)| name.to_owned()).into();
        if known.is_none() {
            names.push(llm.model.clone());
        }
        rows.push(
            Row::choice(
                tr!("Modèle"),
                names,
                Some(known.unwrap_or(CHOICES.len())),
                |config, index| {
                    if let Some((id, _)) = CHOICES.get(index) {
                        (*id).clone_into(&mut config.llm.model);
                    }
                },
            )
            .hint(tr!(
                "Du moins cher au plus cher. Chaque demande est payée à OpenRouter."
            )),
        );
    }
    let asking = Asking {
        model: true,
        ..Asking::default()
    };
    let label = if linked {
        tr!("Reconnecter")
    } else {
        "OpenRouter"
    };
    let row = connect("OpenRouter", label, asking, SIGN_UP);
    rows.push(if linked {
        row
    } else {
        row.main().hint(tr!(
            "Un seul compte pour Claude, GPT et Gemini, sans clé à copier. Tu peux le créer au passage."
        ))
    });
    if online(llm) {
        rows.push(Row::note(
            tr!(
                "Tes demandes et les réponses des applications partiront vers ce service en ligne."
            ),
            Tone::Neutral,
        ));
    }
    Group::new(tr!("Intelligence d’Albert"), rows)
        .about(tr!("Elle comprend tes demandes et choisit les outils."))
}

/// Page Modèle.
pub(super) fn model(control: &Control, config: &Config) -> Vec<Group> {
    let mut fallback = vec![Row::toggle(
        tr!("Utiliser un modèle de repli"),
        config.llm_fallback.is_some(),
        |config, on| config.llm_fallback = on.then(|| fresh(OLLAMA)),
    )];
    if let Some(llm) = &config.llm_fallback {
        fallback.extend(service(
            control,
            llm,
            |config| config.llm_fallback.get_or_insert_with(|| fresh(OLLAMA)),
            Slot::Fallback,
        ));
    }
    let mut images = vec![Row::toggle(
        tr!("Faire décrire les images"),
        config.llm_images.is_some(),
        |config, on| config.llm_images = on.then(|| fresh(OLLAMA)),
    )];
    if let Some(llm) = &config.llm_images {
        images.extend(service(
            control,
            llm,
            |config| config.llm_images.get_or_insert_with(|| fresh(OLLAMA)),
            Slot::Images,
        ));
    }
    vec![
        simple(&config.llm),
        Group::new(
            tr!("Consignes"),
            vec![
                Row::text(
                    tr!("Consignes supplémentaires"),
                    config.instructions.as_str(),
                    |config, text| text.clone_into(&mut config.instructions),
                )
                .hint(tr!("Ajoutées à celles d’AlbertOS à chaque demande."))
                .example(tr!("Tutoie-moi. Le chalet est à Tremblant.")),
            ],
        ),
        Group::new(
            tr!("Modèle principal"),
            service(control, &config.llm, |config| &mut config.llm, Slot::Main),
        )
        .about(tr!("Tout autre service, sur ton réseau ou en ligne."))
        .advanced(),
        Group::new(tr!("Modèle de repli"), fallback)
            .about(tr!("Prend le relais si le modèle principal est en panne."))
            .advanced(),
        Group::new(tr!("Modèle pour les images"), images)
            .about(tr!(
                "Décrit les photos à un modèle qui ne les lit pas. Il n’a pas besoin de savoir appeler des outils."
            ))
            .advanced(),
    ]
}

const PROTOCOLS: [SpeechKind; 2] = [SpeechKind::Wyoming, SpeechKind::OpenAi];

/// Serveur de transcription ou de synthèse ; `spoken` s'il lit les réponses.
fn speech(speech: &Speech, slot: fn(&mut Config) -> &mut Speech, spoken: bool) -> Vec<Row> {
    let wyoming = speech.kind == SpeechKind::Wyoming;
    let example = match (wyoming, spoken) {
        (true, false) => "serveur:10300",
        (true, true) => "serveur:10200",
        (false, _) => "http://serveur:8000/v1",
    };
    let mut rows = vec![
        Row::choice(
            tr!("Protocole"),
            vec![
                "Wyoming".to_owned(),
                tr!("API audio compatible OpenAI").to_owned(),
            ],
            rank(&PROTOCOLS, &speech.kind),
            move |config, index| {
                *slot(config) = Speech {
                    kind: PROTOCOLS[index.min(1)],
                    ..Speech::default()
                };
            },
        ),
        Row::text(
            tr!("Adresse"),
            speech.address.as_str(),
            move |config, text| {
                let speech = slot(config);
                if speech.address != text {
                    text.clone_into(&mut speech.address);
                    speech.api_key = Secret::default();
                }
            },
        )
        .hint(tr!("Vide, ce serveur ne sert pas."))
        .example(example)
        .typed(Nature::Address)
        .find(if wyoming { WYOMING } else { "" }),
    ];
    if !wyoming {
        rows.push(
            Row::text(
                tr!("Modèle"),
                speech.model.as_str(),
                move |config, text| {
                    text.clone_into(&mut slot(config).model);
                },
            )
            .example(if spoken {
                "gpt-4o-mini-tts"
            } else {
                "gpt-4o-mini-transcribe"
            }),
        );
    }
    if spoken {
        rows.push(
            Row::text(tr!("Voix"), speech.voice.as_str(), move |config, text| {
                text.clone_into(&mut slot(config).voice);
            })
            .hint(tr!("Vide, le service choisit sa voix par défaut."))
            .example(if wyoming {
                "fr_FR-siwis-medium"
            } else {
                "alloy"
            }),
        );
    }
    if !wyoming {
        rows.push(Row::secret(
            tr!("Clé d’API"),
            &speech.api_key,
            move |config, key| slot(config).api_key = key,
        ));
    }
    rows
}

/// Serveurs de la voix, montrés sous « Avancé ».
pub(super) fn servers(config: &Config) -> Vec<Group> {
    let wake = vec![
        Row::text(
            tr!("Adresse d’openWakeWord"),
            config.wake.address.as_str(),
            |config, text| text.clone_into(&mut config.wake.address),
        )
        .hint(tr!("Vide, ce serveur ne sert pas."))
        .example("serveur:10400")
        .typed(Nature::Address)
        .find(WYOMING),
        Row::text(
            tr!("Mots écoutés"),
            config.wake.names.join(", "),
            |config, text| {
                let names = text.split(',').map(str::trim);
                config.wake.names = names
                    .filter(|name| !name.is_empty())
                    .map(ToOwned::to_owned)
                    .collect();
            },
        )
        .hint(tr!("Séparés par des virgules. Vide, tous ceux du service."))
        .example("ok_nabu, hey_jarvis"),
    ];
    let about = tr!("Il sert quand aucun modèle de l’appareil n’est choisi.");
    vec![
        Group::new(
            tr!("Serveur de transcription"),
            speech(&config.stt, |config| &mut config.stt, false),
        )
        .about(about),
        Group::new(
            tr!("Serveur de voix"),
            speech(&config.tts, |config| &mut config.tts, true),
        )
        .about(about),
        Group::new(tr!("Serveur du mot de réveil"), wake).about(about),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnait_le_fournisseur() {
        let named = |url: &str, kind| {
            provider(&Llm {
                kind,
                url: url.to_owned(),
                ..Llm::default()
            })
        };
        assert_eq!(named("", LlmKind::Claude), 1);
        assert_eq!(named("https://api.openai.com/v1/", LlmKind::OpenAi), 2);
        assert_eq!(named("http://serveur:11434/v1", LlmKind::OpenAi), OLLAMA);
        assert_eq!(named("http://serveur:8000/v1", LlmKind::OpenAi), OTHER);
        for index in 0..PROVIDERS.len() - 1 {
            assert_eq!(provider(&fresh(index)), index);
        }
    }

    #[test]
    fn l_administration_propose_les_memes_fournisseurs() {
        let page = include_str!("../../../admin/web/settings.js");
        for preset in &PROVIDERS[..OTHER] {
            assert!(page.contains(preset.name), "{}", preset.name);
            let model = format!("model: {:?}", preset.model);
            assert!(page.contains(&model), "{}", preset.model);
            assert!(page.contains(preset.url), "{}", preset.url);
        }
        for (id, name) in CHOICES {
            assert!(page.contains(&format!("[{id:?}, {name:?}]")), "{id}");
        }
    }

    #[test]
    fn relier_openrouter_garde_le_modele_choisi() {
        let mut llm = fresh(OLLAMA);
        link_model(&mut llm, Secret::new("une"));
        assert_eq!(
            (provider(&llm), llm.model.as_str()),
            (OPENROUTER, CHOICES[0].0)
        );
        CHOICES[3].0.clone_into(&mut llm.model);
        link_model(&mut llm, Secret::new("deux"));
        assert_eq!(
            (llm.model.as_str(), llm.api_key.reveal()),
            (CHOICES[3].0, "deux")
        );
    }
}
