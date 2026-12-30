//! Modèles proposés : adresse figée, taille et empreinte de chaque fichier.
//!
//! Un modèle dont la licence interdit tout usage commercial n'est ni dans le dépôt ni dans
//! l'image : l'appareil le prend à sa source, après avoir montré sa licence.

use serde::Serialize;

/// Taille la plus grande d'un mot de réveil ajouté à la main.
pub const WORD_MOST: usize = 20 * 1024 * 1024;

/// Usage d'un modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Transcription.
    Speech,
    /// Voix de synthèse.
    Voice,
    /// Mot de réveil.
    Word,
}

#[derive(Debug)]
pub struct File {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Debug)]
pub struct Model {
    pub id: &'static str,
    pub kind: Kind,
    /// Nom affiché ; pour un mot de réveil, ce qu'il faut dire.
    pub name: &'static str,
    /// Code de langue ; vide, il en connaît plusieurs.
    pub language: &'static str,
    pub license: &'static str,
    /// Page de ses auteurs.
    pub about: &'static str,
    /// Dossier des fichiers, à une révision qui ne change plus.
    pub base: &'static str,
    pub files: &'static [File],
}

const fn file(name: &'static str, size: u64, sha256: &'static str) -> File {
    File { name, size, sha256 }
}

const OWW: &str = "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1";
const OWW_ABOUT: &str = "https://github.com/dscripka/openWakeWord";
const NOT_COMMERCIAL: &str = "CC BY-NC-SA 4.0";

/// Modèles communs à tous les mots de réveil, pris avec le premier.
pub const WAKE: &[File] = &[
    file(
        "melspectrogram.onnx",
        1_087_958,
        "ba2b0e0f8b7b875369a2c89cb13360ff53bac436f2895cced9f479fa65eb176f",
    ),
    file(
        "embedding_model.onnx",
        1_326_578,
        "70d164290c1d095d1d4ee149bc5e00543250a7316b59f31d056cff7bd3075c1f",
    ),
];
pub const WAKE_BASE: &str = OWW;

macro_rules! voice {
    ($id:literal, $name:literal, $language:literal, $license:literal, $about:literal, $revision:literal,
     $size:literal, $onnx:literal, $json_size:literal, $json:literal, $tokens_size:literal, $tokens:literal) => {
        Model {
            id: $id,
            kind: Kind::Voice,
            name: $name,
            language: $language,
            license: $license,
            about: $about,
            base: concat!(
                "https://huggingface.co/csukuangfj/vits-piper-",
                $id,
                "/resolve/",
                $revision
            ),
            files: &[
                file(concat!($id, ".onnx"), $size, $onnx),
                file(concat!($id, ".onnx.json"), $json_size, $json),
                file("tokens.txt", $tokens_size, $tokens),
            ],
        }
    };
}

/// Tous les modèles, dans l'ordre où on les montre.
pub const MODELS: &[Model] = &[
    Model {
        id: "fluid-speech-pro",
        kind: Kind::Speech,
        name: "Fluid Speech Pro",
        language: "",
        license: "CC BY 4.0",
        about: "https://huggingface.co/rhasspy/fluid-speech-pro-onnx-int8",
        base: "https://huggingface.co/rhasspy/fluid-speech-pro-onnx-int8/resolve/b44d4b4a84034f9e65b2a34a8333ea1b518c201e",
        files: &[
            file(
                "encoder-model.int8.onnx",
                961_733,
                "dcf6232d6577c32a0b084ef31df85a24392b9e76e8af5934ef11a08cd37fbd3c",
            ),
            file(
                "encoder-model.int8.onnx.data",
                745_971_712,
                "d2f8bfbb1fa399f207cde85aa3fabee0d67f6730cb31cbf31832c10de69f9c3c",
            ),
            file(
                "decoder.int8.onnx",
                4_797,
                "0bd3e225124a8a90373e500f62516270fd85fdf42237aa569489b232d21cac08",
            ),
            file(
                "decoder.int8.onnx.data",
                47_251_456,
                "632c3cbf59d3e52d2f7f4dda3bf8e28c045f7a3bb3dbef0f44529ba63926efaa",
            ),
            file(
                "joiner.int8.onnx",
                2_823,
                "35a1bfe4d6be77075f77d6fbb2240af97590d4cbdfae41115f89db3208ca1ea1",
            ),
            file(
                "joiner.int8.onnx.data",
                6_564_352,
                "7473427ab99417fae8cf7025ba11507cb5dcc223194bae2f79064dde0936d0af",
            ),
            file(
                "tokens.txt",
                93_939,
                "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
            ),
        ],
    },
    voice!(
        "fr_FR-siwis-medium",
        "Siwis",
        "fr",
        "CC BY 4.0",
        "https://datashare.is.ed.ac.uk/handle/10283/2353",
        "6b956227093bc8f9c05e5549508c4a510e97ef26",
        63_201_421,
        "830f55d861ce7c8a442fd5593890ff5ee50c9d5efd4c4f42d24d537fe46d2d52",
        4_875,
        "39479916c2db192b5ac9764daddd0c744d83e023ad890c6976c0633ae4df8959",
        921,
        "87c8ef66eae5473ed0cc0366b3964c736ca6c5f676c979522ea31234e47430b9"
    ),
    voice!(
        "en_GB-alba-medium",
        "Alba",
        "en",
        "CC BY 4.0",
        "https://datashare.ed.ac.uk/handle/10283/3270",
        "7e469a54c7a4f5bd191cae788e197266e2c9c5ac",
        63_201_430,
        "c904d007a8047ab13628b021351b983d0a2627c0d7a81c64a6fe9ad661adb1cf",
        4_888,
        "aa965a2f02ecced632c2694e1fc72bbff6d65f265fab567ca945918c73dd89f4",
        921,
        "87c8ef66eae5473ed0cc0366b3964c736ca6c5f676c979522ea31234e47430b9"
    ),
    voice!(
        "es_ES-davefx-medium",
        "Davefx",
        "es",
        "CC0",
        "https://github.com/NabuCasa/voice-datasets",
        "d5cddb304d484989611c1684db8878d4ef2fc506",
        63_201_422,
        "329fc723ef304f8688df9ef819eea169a4181f60a77f53e087b19dbca07b09f8",
        4_817,
        "0e0dda87c732f6f38771ff274a6380d9252f327dca77aa2963d5fbdf9ec54842",
        907,
        "2619c1a9de1bcf928162f40c583caf39368cfd6b2340c7bcad51dc634411ec36"
    ),
    voice!(
        "it_IT-paola-medium",
        "Paola",
        "it",
        "CC0",
        "https://huggingface.co/datasets/paolapersico1/Voice-Dataset-Italian",
        "b2d11ae8ce81120ba05f39fb43ecbff2d6d634ea",
        63_511_166,
        "cbe315465f8a0be7db8b40f922fe906cf202996b0e15d388c540e9ac3d4b7fd7",
        7_099,
        "aea19c0a7fce29fbc359b93f10e7902854401e4c95ae2ea328ae516b15d296cf",
        921,
        "95064d2a5d6b029c6710f9c83062a4401cbcee9678e419f381ca3b18a690983d"
    ),
    voice!(
        "pt_BR-faber-medium",
        "Faber",
        "pt",
        "CC0",
        "https://github.com/NabuCasa/voice-datasets",
        "4f385076a8f9d5bc7b4cd9fea4dc77e6e8ca8167",
        63_201_428,
        "39fb6b580d6d40a3230b7a9d0851d282074537b9694892b5b3cd90ff87c6cbb3",
        4_855,
        "7e694de195ae3fc36dd732c445eb04fb49b649854893cb5506b978f0d50a1d6f",
        907,
        "2619c1a9de1bcf928162f40c583caf39368cfd6b2340c7bcad51dc634411ec36"
    ),
    Model {
        id: "hey_jarvis",
        kind: Kind::Word,
        name: "Hey Jarvis",
        language: "",
        license: NOT_COMMERCIAL,
        about: OWW_ABOUT,
        base: OWW,
        files: &[file(
            "hey_jarvis_v0.1.onnx",
            1_271_370,
            "94a13cfe60075b132f6a472e7e462e8123ee70861bc3fb58434a73712ee0d2cb",
        )],
    },
    Model {
        id: "hey_mycroft",
        kind: Kind::Word,
        name: "Hey Mycroft",
        language: "",
        license: NOT_COMMERCIAL,
        about: OWW_ABOUT,
        base: OWW,
        files: &[file(
            "hey_mycroft_v0.1.onnx",
            857_691,
            "c2a311e8fa1338de89c31b3b46dc4dffd4af2f9a8d6ddead48893c2d301b1f18",
        )],
    },
    Model {
        id: "alexa",
        kind: Kind::Word,
        name: "Alexa",
        language: "",
        license: NOT_COMMERCIAL,
        about: OWW_ABOUT,
        base: OWW,
        files: &[file(
            "alexa_v0.1.onnx",
            854_246,
            "6ff566a01d12670e8d9e3c59da32651db1575d17272a601b7f8a39283dfbae3e",
        )],
    },
];

/// Voix proposée pour `language`, comme `fr` : `current` si elle convient déjà.
#[must_use]
pub fn voice_for(language: &str, current: &str) -> Option<&'static str> {
    let language = language.get(..2)?;
    let voices = MODELS.iter().filter(|model| model.kind == Kind::Voice);
    let mut voices = voices.filter(|model| model.language == language);
    let kept = voices.clone().find(|model| model.id == current);
    kept.or_else(|| voices.next()).map(|model| model.id)
}

/// Premier modèle proposé pour cet usage.
#[must_use]
pub fn first_of(kind: Kind) -> Option<&'static str> {
    let mut models = MODELS.iter().filter(|model| model.kind == kind);
    models.next().map(|model| model.id)
}

/// Cherche un modèle par son identifiant.
pub fn find(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_fiche_est_complete() {
        for model in MODELS {
            assert_eq!(find(model.id).unwrap().name, model.name);
            assert!(model.base.starts_with("https://"), "{}", model.id);
            for file in model.files.iter().chain(WAKE) {
                assert!(file.size > 0 && file.sha256.len() == 64, "{}", file.name);
                assert!(!file.name.contains('/') && !file.name.starts_with('.'));
            }
        }
    }
}
