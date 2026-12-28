//! Pièces jointes à une demande : ce que l'on choisit dans le dossier partagé, ce qui est
//! ouvert dans la page Média, et l'essai d'un modèle avec des fichiers connus.

use std::path::PathBuf;
use std::sync::Arc;

use albertos_core::Error;
use albertos_core::attachment::{Attachment, MAX_BYTES, MAX_TEXT, Reads, Scribe, Sort};
use albertos_core::config::Llm;
use albertos_core::media::Kind;
use albertos_core::people::Who;
use albertos_core::provider::{Message, SpeechToText, ToolSpec};
use albertos_core::tool::{ToolOutput, ToolProvider};
use albertos_core::voice::wav;
use albertos_i18n::tr;
use albertos_link::media::Work;
use albertos_media::catalog::{Entry, kind_of};
use albertos_media::decoder::{Decoder, Output};
use albertos_media::folder::{Folder, is_text};
use albertos_media::source::Source;
use albertos_media::studio::Studio;
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use wyoming::AudioFormat;

/// Côté d'une image donnée au modèle : au-delà, elle coûte sans rien montrer de plus.
const SIDE: u32 = 1024;
/// Images tirées d'une vidéo.
const STILLS: u32 = 8;
/// Secondes d'un son.
const SECONDS: usize = 30;
/// Du son rendu par le décodeur, à 48 kHz en stéréo, à celui du micro : octets de 3 instants.
const STEP: usize = 12;
/// Octets d'une seconde de son du décodeur.
const SECOND: usize = 48_000 * 4;
/// Morceau de son donné à la transcription.
const CHUNK: usize = 3_200;
const LOOK: &str = "look_at_screen";

/// Ce que l'on peut joindre.
#[derive(Debug, Clone)]
pub struct Pieces {
    folder: Folder,
    studio: Studio,
}

impl Pieces {
    /// Choisit dans `root`, le dossier partagé.
    #[must_use]
    pub fn new(root: PathBuf, studio: Studio) -> Self {
        Self {
            folder: Folder::new(root).with_documents(),
            studio,
        }
    }

    /// Dossiers et fichiers de `folder` que l'on peut joindre.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est plus là.
    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>, Error> {
        self.folder.entries(folder).await
    }

    /// Prépare le fichier `item`.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'est plus là, s'il est illisible ou trop gros.
    pub async fn load(&self, item: &str) -> Result<Vec<Attachment>, Error> {
        let path = self.folder.path(item).await?;
        let name = item.rsplit('/').next().unwrap_or(item).to_owned();
        let source = Source::File(path.clone());
        let decoder = &self.studio.decoder;
        let piece = |name: String, sort, data: Vec<u8>| Attachment {
            name,
            sort,
            data: Arc::new(data),
            path: Some(path.clone()),
        };
        Ok(match kind_of(&name) {
            Some(Kind::Photo) => {
                let image = decoder.still(&source, (SIDE, SIDE), 0.0).await?;
                vec![piece(name, Sort::Image, image)]
            }
            Some(Kind::Film) => {
                let length = decoder.probe(&source).await?.seconds.unwrap_or(0.0);
                let mut images = Vec::new();
                for part in 0..STILLS {
                    // Au milieu de chaque part : le début et la fin sont souvent noirs.
                    let start = length * (f64::from(part) + 0.5) / f64::from(STILLS);
                    match decoder.still(&source, (SIDE, SIDE), start).await {
                        Ok(image) => {
                            let name = format!("{name}, {start:.0} s");
                            images.push(piece(name, Sort::Image, image));
                        }
                        // Une image manquée n'empêche pas les autres ; aucune, si.
                        Err(error) if part + 1 == STILLS && images.is_empty() => return Err(error),
                        Err(_) => {}
                    }
                    if length <= 0.0 {
                        break;
                    }
                }
                images
            }
            Some(Kind::Sound) => vec![piece(name, Sort::Sound, excerpt(decoder, &source).await?)],
            None if is_text(&name) => {
                // Quatre octets par lettre au plus : le reste serait coupé de toute façon.
                let data = read(&path, MAX_TEXT * 4 + 1).await?;
                vec![piece(name, Sort::Text, data)]
            }
            None => {
                let data = read(&path, MAX_BYTES + 1).await?;
                if data.len() > MAX_BYTES {
                    return Err(Error::tool(tr!("ce fichier dépasse 20 Mo")));
                }
                vec![piece(name, Sort::Document, data)]
            }
        })
    }

    /// L'image ouverte dans la page Média, telle qu'on la voit.
    #[must_use]
    pub fn seen(&self) -> Option<Attachment> {
        let now = self.studio.player.now().view?;
        if now.kind == Kind::Film {
            let frame = self.studio.player.frames().borrow().clone()?;
            let mut data = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 80)
                .encode(
                    &frame.pixels,
                    frame.width,
                    frame.height,
                    image::ExtendedColorType::Rgb8,
                )
                .ok()?;
            return Attachment::image(&now.title, Arc::new(data));
        }
        Attachment::image(&now.title, now.picture?.0)
    }
}

async fn read(path: &std::path::Path, most: usize) -> Result<Vec<u8>, Error> {
    let lost = |error| Error::tool(tr!("ce fichier n’est plus là")).with_source(error);
    let file = tokio::fs::File::open(path).await.map_err(lost)?;
    let mut data = Vec::new();
    let mut file = file.take(most as u64);
    file.read_to_end(&mut data).await.map_err(lost)?;
    Ok(data)
}

/// Trente premières secondes d'un son, en WAV comme celui du micro.
async fn excerpt(decoder: &Decoder, source: &Source) -> Result<Vec<u8>, Error> {
    let mut session = decoder.play(source, Work::Sound { start: 0.0 }).await?;
    let mut heard = Vec::new();
    while heard.len() < SECONDS * SECOND {
        match session.next().await {
            Some(Output::Sound(block)) => heard.extend(block),
            Some(Output::Failed(detail)) => {
                return Err(Error::tool(tr!("Média illisible")).with_source(detail));
            }
            Some(Output::Done) | None => break,
            Some(_) => {}
        }
    }
    heard.truncate(SECONDS * SECOND);
    wav(&reduce(&heard), AudioFormat::MIC)
}

/// De 48 kHz stéréo à 16 kHz mono : la moyenne de trois instants, des deux côtés.
fn reduce(sound: &[u8]) -> Vec<u8> {
    let (steps, _rest) = sound.as_chunks::<STEP>();
    steps
        .iter()
        .flat_map(|step| {
            let (samples, _none) = step.as_chunks::<2>();
            let sum: i32 = samples
                .iter()
                .map(|pair| i32::from(i16::from_le_bytes(*pair)))
                .sum();
            i16::try_from(sum / 6).unwrap_or_default().to_le_bytes()
        })
        .collect()
}

/// Tire le texte des documents et des sons, sans rien faire sortir de la maison.
pub(crate) struct Reader {
    pub(crate) decoder: Decoder,
    /// Transcription du moment, si elle se fait dans la maison.
    pub(crate) ear: Ear,
}

type Ear = Box<dyn Fn() -> Option<Arc<dyn SpeechToText>> + Send + Sync>;

#[async_trait]
impl Scribe for Reader {
    async fn text(&self, piece: &Attachment) -> Result<String, Error> {
        if piece.sort == Sort::Document {
            let missing = || Error::tool(tr!("ce fichier n’est plus là"));
            let path = piece.path.clone().ok_or_else(missing)?;
            return self.decoder.text(&Source::File(path)).await;
        }
        let deaf = || Error::config(tr!("aucune transcription dans la maison"));
        let ear = (self.ear)().ok_or_else(deaf)?;
        let (give, sound) = mpsc::channel(8);
        // L'en-tête WAV écrit plus haut fait 44 octets.
        let samples = piece.data.get(44..).unwrap_or_default().to_vec();
        let send = async move {
            for chunk in samples.chunks(CHUNK) {
                if give.send(chunk.to_vec()).await.is_err() {
                    break;
                }
            }
        };
        let (text, ()) = tokio::join!(ear.transcribe(sound), send);
        text
    }
}

/// « C'est où, cette photo ? » : donne au modèle ce qui est ouvert dans la page Média.
pub(crate) struct Look(pub(crate) Pieces);

#[async_trait]
impl ToolProvider for Look {
    fn is_foreign(&self, _: &str) -> bool {
        true
    }

    fn specs(&self, _: &Who) -> Vec<ToolSpec> {
        // Rien d'ouvert, rien à regarder : un petit modèle n'a pas à y penser.
        if self.0.studio.player.now().view.is_none() {
            return Vec::new();
        }
        vec![ToolSpec {
            name: LOOK.to_owned(),
            description: tr!(
                "Regarde la photo ou la vidéo ouverte à l'écran, pour répondre à une question sur elle."
            )
            .to_owned(),
            parameters: json!({ "type": "object", "properties": {} }),
            acts: false,
        }]
    }

    fn in_background(&self) -> bool {
        false
    }

    async fn call(&self, _: &Who, _: &str, _: &Value) -> Result<ToolOutput, Error> {
        let missing = || Error::tool(tr!("aucune image n’est ouverte"));
        let image = self.0.seen().ok_or_else(missing)?;
        Ok(ToolOutput {
            summary: tr!("L'image suit.").to_owned(),
            images: vec![image],
            ..ToolOutput::default()
        })
    }
}

/// Fait lire à `llm` une image et un document connus ; rend ce qu'il sait vraiment lire.
///
/// # Errors
///
/// Échoue si le modèle ne répond même pas à du texte.
pub(crate) async fn try_model(llm: &Llm) -> Result<Reads, Error> {
    // Les fichiers sont ceux d'AlbertOS : ils peuvent partir en ligne sans rien révéler.
    let model = albertos_llm::language_model(llm)?;
    let ask = async |messages: &[Message]| {
        let reply = model.complete(messages, &[], &mut |_| {}).await;
        reply.map(|reply| reply.text)
    };
    ask(&[Message::User("Réponds seulement : oui.".to_owned())]).await?;
    let read = async |sort, name: &str, data: &[u8], number: &str| {
        let files = vec![Attachment {
            name: name.to_owned(),
            sort,
            data: Arc::new(data.to_vec()),
            path: None,
        }];
        let question = "Quel nombre est écrit dans la pièce jointe ? Réponds seulement par ce \
                        nombre, en chiffres. Si tu ne la vois pas, réponds : non.";
        let asked = [
            Message::Files {
                files,
                note: String::new(),
            },
            Message::User(question.to_owned()),
        ];
        ask(&asked).await.is_ok_and(|text| text.contains(number))
    };
    let image = include_bytes!("../essais/nombre.jpg");
    let document = include_bytes!("../essais/nombre.pdf");
    Ok(Reads {
        image: read(Sort::Image, "nombre.jpg", image, "47").await,
        document: read(Sort::Document, "nombre.pdf", document, "83").await,
        sound: model.reads().await.sound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Photo, vidéo, son, document et texte, par le vrai programme isolé.
    #[tokio::test]
    #[ignore = "demande ffmpeg et albertos-decoder"]
    async fn chaque_fichier_devient_une_piece() {
        struct Silent;
        #[async_trait]
        impl SpeechToText for Silent {
            async fn transcribe(
                &self,
                mut audio: mpsc::Receiver<Vec<u8>>,
            ) -> Result<String, Error> {
                let mut size = 0;
                while let Some(chunk) = audio.recv().await {
                    size += chunk.len();
                }
                Ok(format!("{size} octets"))
            }
        }
        let folder = tempfile::tempdir().unwrap();
        let shared = folder.path().join("media/fichiers");
        std::fs::create_dir_all(&shared).unwrap();
        let make = |name: &str, args: &[&str]| {
            let mut command = std::process::Command::new("ffmpeg");
            command
                .args(["-loglevel", "error", "-f", "lavfi"])
                .args(args);
            assert!(command.arg(shared.join(name)).status().unwrap().success());
        };
        make(
            "cour.png",
            &["-i", "testsrc=size=3000x1500", "-frames:v", "1"],
        );
        make("film.mp4", &["-i", "testsrc=duration=8:rate=5"]);
        make("note.mp3", &["-i", "sine=duration=40"]);
        std::fs::write(
            shared.join("bail.pdf"),
            include_bytes!("../essais/nombre.pdf"),
        )
        .unwrap();
        std::fs::write(shared.join("notes.txt"), "Été").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", shared.join("sortie.txt")).unwrap();

        let (events, _received) = mpsc::unbounded_channel();
        let control = crate::control::Control::new(folder.path(), events).unwrap();
        let program =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/albertos-decoder");
        let mut studio = control.studio().clone();
        studio.decoder = studio.decoder.with_program(program);
        let decoder = studio.decoder.clone();
        let pieces = Pieces::new(shared.clone(), studio);

        let load = async |name: &str| pieces.load(name).await.unwrap();
        let photo = load("cour.png").await;
        let size = image::load_from_memory(&photo[0].data).unwrap();
        assert_eq!((size.width(), size.height()), (1024, 512));
        let film = load("film.mp4").await;
        assert!(film.len() == 8 && film.iter().all(|piece| piece.sort == Sort::Image));
        assert_eq!(film[7].name, "film.mp4, 8 s");
        let sound = load("note.mp3").await;
        // Trente secondes à 16 kHz, et l'en-tête.
        assert_eq!(sound[0].data.len(), 30 * 32_000 + 44);
        assert_eq!(load("notes.txt").await[0].data.as_slice(), "Été".as_bytes());
        pieces.load("sortie.txt").await.unwrap_err();
        pieces.load("../../config.toml").await.unwrap_err();

        let reader = Reader {
            decoder: decoder.clone(),
            ear: Box::new(|| Some(Arc::new(Silent))),
        };
        assert_eq!(
            reader
                .text(&load("bail.pdf").await[0])
                .await
                .unwrap()
                .trim(),
            "Le nombre est 83"
        );
        assert_eq!(reader.text(&sound[0]).await.unwrap(), "960000 octets");
        let deaf = Reader {
            decoder,
            ear: Box::new(|| None),
        };
        deaf.text(&sound[0]).await.unwrap_err();
    }

    #[test]
    fn un_son_passe_a_celui_du_micro() {
        let instant = [100_i16, 200].map(i16::to_le_bytes).concat();
        let sound = instant.repeat(7);
        // Sept instants : deux pas entiers, le reste est perdu.
        assert_eq!(reduce(&sound), 150_i16.to_le_bytes().repeat(2));
    }
}
