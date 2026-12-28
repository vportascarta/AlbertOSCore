//! Modèle de l'assistant, et serveurs de la voix.

use albertos_core::Error;
use albertos_core::config::{Config, Llm, LlmKind, Secret, Speech, SpeechKind};
use albertos_i18n::tr;

use super::{Group, Row, Tone, rank};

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

fn fresh(index: usize) -> Llm {
    let preset = &PROVIDERS[index.min(OTHER)];
    Llm {
        kind: preset.kind,
        url: preset.url.to_owned(),
        model: preset.model.to_owned(),
        api_key: Secret::default(),
    }
}

/// Vérifie que chaque modèle a de quoi répondre.
///
/// # Errors
///
/// Échoue avec ce qui manque.
pub(super) fn complete(config: &Config) -> Result<(), Error> {
    for llm in [Some(&config.llm), config.llm_fallback.as_ref()]
        .into_iter()
        .flatten()
    {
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
fn service(llm: &Llm, slot: fn(&mut Config) -> &mut Llm) -> Vec<Row> {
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
                }
            })
            .example("http://serveur:11434/v1"),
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
    if preset.key && !preset.address {
        rows.push(Row::note(
            tr!("Tes demandes et les réponses des modules partiront vers ce service en ligne."),
            Tone::Neutral,
        ));
    }
    rows
}

/// Page Modèle.
pub(super) fn model(config: &Config) -> Vec<Group> {
    let mut fallback = vec![Row::toggle(
        tr!("Utiliser un modèle de repli"),
        config.llm_fallback.is_some(),
        |config, on| config.llm_fallback = on.then(|| fresh(OLLAMA)),
    )];
    if let Some(llm) = &config.llm_fallback {
        fallback.extend(service(llm, |config| {
            config.llm_fallback.get_or_insert_with(|| fresh(OLLAMA))
        }));
    }
    vec![
        Group::new(
            tr!("Modèle principal"),
            service(&config.llm, |config| &mut config.llm),
        )
        .about(tr!("Il comprend tes demandes et choisit les outils.")),
        Group::new(tr!("Modèle de repli"), fallback)
            .about(tr!("Prend le relais si le modèle principal est en panne.")),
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
        .example(example),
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

/// Serveurs de la voix, sous « Avancé ».
pub(super) fn servers(config: &Config) -> Vec<Group> {
    let wake = vec![
        Row::text(
            tr!("Adresse d’openWakeWord"),
            config.wake.address.as_str(),
            |config, text| text.clone_into(&mut config.wake.address),
        )
        .hint(tr!("Vide, ce serveur ne sert pas."))
        .example("serveur:10400"),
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
        Group::new(tr!("Serveur du mot de réveil"), wake)
            .about(about)
            .advanced(),
        Group::new(
            tr!("Serveur de transcription"),
            speech(&config.stt, |config| &mut config.stt, false),
        )
        .about(about)
        .advanced(),
        Group::new(
            tr!("Serveur de voix"),
            speech(&config.tts, |config| &mut config.tts, true),
        )
        .about(about)
        .advanced(),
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
    }
}
