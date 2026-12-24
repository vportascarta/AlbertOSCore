use std::fmt;
use std::time::Duration;

use albertos_i18n::tr;
use serde_json::{Map, Value, json};
use tokio::io::{BufReader, BufWriter};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::error::ErrorKind;
use crate::event::{Event, read_event, write_event};
use crate::{AudioFormat, Error};

/// Attente d'une connexion TCP sur le réseau local ; au-delà, le serveur est éteint ou injoignable.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Attente d'une réponse : couvre le premier chargement d'un modèle sur un petit GPU.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

type Reader = BufReader<OwnedReadHalf>;
type Writer = BufWriter<OwnedWriteHalf>;

/// Texte reconnu dans un enregistrement.
///
/// Sa forme `Debug` masque le texte : c'est ce que les gens disent chez eux.
#[derive(Clone, PartialEq, Eq)]
pub struct Transcript {
    /// Texte reconnu, sans espaces aux extrémités.
    pub text: String,
    /// Langue annoncée par le service.
    pub language: Option<String>,
}

impl fmt::Debug for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transcript")
            .field(
                "text",
                &format_args!("<{} octets masqués>", self.text.len()),
            )
            .field("language", &self.language)
            .finish()
    }
}

/// Mot de réveil entendu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// Nom du modèle déclenché.
    pub name: Option<String>,
}

/// Modèles et voix offerts par un service.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    /// Modèles de transcription.
    pub asr_models: Vec<String>,
    /// Voix de synthèse.
    pub tts_voices: Vec<String>,
    /// Modèles de mot de réveil.
    pub wake_models: Vec<String>,
}

/// Choix de la voix ; vide, le service utilise sa voix par défaut.
#[derive(Debug, Clone, Default)]
pub struct SynthesizeOptions {
    /// Nom d'une voix listée dans [`Info::tts_voices`].
    pub voice: Option<String>,
    /// Langue, utilisée quand aucune voix n'est nommée.
    pub language: Option<String>,
}

/// Accès à un service Wyoming désigné par `hôte:port`.
///
/// Chaque requête ouvre sa propre connexion.
#[derive(Debug, Clone)]
pub struct Client {
    address: String,
    connect_timeout: Duration,
    reply_timeout: Duration,
}

impl Client {
    /// Prépare l'accès à `address` sans ouvrir de connexion.
    #[must_use]
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            connect_timeout: CONNECT_TIMEOUT,
            reply_timeout: REPLY_TIMEOUT,
        }
    }

    /// Change l'attente maximale d'un message du service.
    #[must_use]
    pub fn reply_timeout(mut self, value: Duration) -> Self {
        self.reply_timeout = value;
        self
    }

    async fn connect(&self) -> Result<(Reader, Writer), Error> {
        let stream = timeout(self.connect_timeout, TcpStream::connect(&self.address))
            .await
            .map_err(|_elapsed| Error::new(ErrorKind::Timeout("connexion")))??;
        stream.set_nodelay(true)?;
        let (read, write) = stream.into_split();
        Ok((BufReader::new(read), BufWriter::new(write)))
    }

    /// Liste les modèles et les voix du service.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable, muet ou répond un message invalide.
    pub async fn describe(&self) -> Result<Info, Error> {
        let (mut reader, mut writer) = self.connect().await?;
        write_event(&mut writer, &Event::new("describe")).await?;
        loop {
            let event = self.next(&mut reader).await?;
            if event.kind == "info" {
                return Ok(Info {
                    asr_models: names(&event.data, "asr", "models"),
                    tts_voices: names(&event.data, "tts", "voices"),
                    wake_models: names(&event.data, "wake", "models"),
                });
            }
        }
    }

    /// Transcrit l'audio reçu sur `audio` (format [`AudioFormat::MIC`]).
    /// Fermer le canal marque la fin de la parole : la détection de silence
    /// revient à l'appelant. `partial` reçoit le texte provisoire, s'il y en a.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable, muet, ferme la connexion ou signale une erreur.
    pub async fn transcribe(
        &self,
        language: &str,
        audio: mpsc::Receiver<Vec<u8>>,
        mut partial: impl FnMut(&str) + Send,
    ) -> Result<Transcript, Error> {
        let (mut reader, mut writer) = self.connect().await?;
        let request = Event::new("transcribe").with_data(json!({ "language": language }));
        write_event(&mut writer, &request).await?;

        let send = send_audio(&mut writer, AudioFormat::MIC, audio);
        let receive = async {
            loop {
                let event = next_event(&mut reader).await?;
                match event.kind.as_str() {
                    "transcript" => {
                        return Ok(Transcript {
                            text: event
                                .str_field("text")
                                .unwrap_or_default()
                                .trim()
                                .to_owned(),
                            language: event.str_field("language").map(str::to_owned),
                        });
                    }
                    "transcript-chunk" => partial(event.str_field("text").unwrap_or_default()),
                    _ => {}
                }
            }
        };
        // Le délai de réponse ne court qu'une fois tout l'audio envoyé.
        exchange(send, receive, self.reply_timeout, "transcription").await
    }

    /// Synthétise `text` et transmet chaque bloc audio dès son arrivée.
    ///
    /// Abandonner le récepteur interrompt la synthèse (barge-in).
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable, muet, ferme la connexion ou signale une erreur.
    pub async fn synthesize(
        &self,
        text: &str,
        options: &SynthesizeOptions,
        audio: mpsc::Sender<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        let (mut reader, mut writer) = self.connect().await?;
        let voice = if options.voice.is_some() || options.language.is_some() {
            let mut voice = Map::new();
            if let Some(name) = &options.voice {
                voice.insert("name".into(), name.clone().into());
            }
            if let Some(language) = &options.language {
                voice.insert("language".into(), language.clone().into());
            }
            Value::Object(voice)
        } else {
            Value::Null
        };
        let request = Event::new("synthesize").with_data(json!({ "text": text, "voice": voice }));
        write_event(&mut writer, &request).await?;

        loop {
            let event = self.next(&mut reader).await?;
            match event.kind.as_str() {
                "audio-chunk" => {
                    let format = audio_format(&event.data)?;
                    if audio.send((format, event.payload)).await.is_err() {
                        return Ok(());
                    }
                }
                "audio-stop" => return Ok(()),
                _ => {}
            }
        }
    }

    /// Écoute le flux jusqu'au mot de réveil.
    ///
    /// Une liste `names` vide active tous les modèles du service.
    /// Retourne `None` si le canal se ferme sans détection.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable, ferme la connexion ou signale une erreur.
    pub async fn detect(
        &self,
        names: &[&str],
        audio: mpsc::Receiver<Vec<u8>>,
    ) -> Result<Option<Detection>, Error> {
        let (mut reader, mut writer) = self.connect().await?;
        let names = if names.is_empty() {
            Value::Null
        } else {
            json!(names)
        };
        let request = Event::new("detect").with_data(json!({ "names": names }));
        write_event(&mut writer, &request).await?;

        let send = send_audio(&mut writer, AudioFormat::MIC, audio);
        let receive = async {
            loop {
                let event = next_event(&mut reader).await?;
                match event.kind.as_str() {
                    "detection" => {
                        let name = event.str_field("name").map(str::to_owned);
                        return Ok(Some(Detection { name }));
                    }
                    "not-detected" => return Ok(None),
                    _ => {}
                }
            }
        };
        exchange(send, receive, self.reply_timeout, tr!("mot de réveil")).await
    }

    async fn next(&self, reader: &mut Reader) -> Result<Event, Error> {
        timeout(self.reply_timeout, next_event(reader))
            .await
            .map_err(|_elapsed| Error::new(ErrorKind::Timeout(tr!("réponse"))))?
    }
}

/// Message suivant ; une erreur du service ou une fermeture deviennent des `Err`.
async fn next_event(reader: &mut Reader) -> Result<Event, Error> {
    let event = read_event(reader)
        .await?
        .ok_or_else(|| Error::new(ErrorKind::Closed))?;
    if event.kind == "error" {
        return Err(Error::new(ErrorKind::Service {
            text: event
                .str_field("text")
                .unwrap_or(tr!("erreur inconnue"))
                .to_owned(),
            code: event.str_field("code").map(str::to_owned),
        }));
    }
    Ok(event)
}

async fn send_audio(
    writer: &mut Writer,
    format: AudioFormat,
    mut audio: mpsc::Receiver<Vec<u8>>,
) -> Result<(), Error> {
    let header = json!({ "rate": format.rate, "width": format.width, "channels": format.channels });
    write_event(writer, &Event::new("audio-start").with_data(header.clone())).await?;
    while let Some(chunk) = audio.recv().await {
        let event = Event::new("audio-chunk")
            .with_data(header.clone())
            .with_payload(chunk);
        write_event(writer, &event).await?;
    }
    write_event(writer, &Event::new("audio-stop")).await
}

/// Envoie et reçoit en même temps : la réponse (ou l'erreur) peut précéder la fin de l'envoi.
async fn exchange<T>(
    send: impl Future<Output = Result<(), Error>>,
    receive: impl Future<Output = Result<T, Error>>,
    reply_timeout: Duration,
    what: &'static str,
) -> Result<T, Error> {
    tokio::pin!(send, receive);
    let upload = tokio::select! {
        biased;
        result = &mut receive => return result,
        result = &mut send => result,
    };
    // Si l'envoi a échoué, l'erreur du service est plus utile que « broken pipe ».
    match (upload, timeout(reply_timeout, receive).await) {
        (_, Ok(Ok(value))) => Ok(value),
        (_, Ok(Err(error))) if error.is_service() => Err(error),
        (Err(error), _) | (Ok(()), Ok(Err(error))) => Err(error),
        (Ok(()), Err(_elapsed)) => Err(Error::new(ErrorKind::Timeout(what))),
    }
}

/// Noms des entrées `list` de chaque programme d'un domaine du message `info`.
fn names(info: &Map<String, Value>, domain: &str, list: &str) -> Vec<String> {
    info.get(domain)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|program| program.get(list).and_then(Value::as_array))
        .flatten()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

fn audio_format(data: &Map<String, Value>) -> Result<AudioFormat, Error> {
    let number = |name: &str| {
        data.get(name)
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
            .ok_or_else(|| Error::protocol(tr!("format audio : {name} invalide", name)))
    };
    let small = |name: &str| {
        u16::try_from(number(name)?)
            .map_err(|error| Error::protocol(tr!("format audio : {name} : {error}", name, error)))
    };
    Ok(AudioFormat {
        rate: u32::try_from(number("rate")?)
            .map_err(|error| Error::protocol(tr!("format audio : rate : {error}", error)))?,
        width: small("width")?,
        channels: small("channels")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_ne_montre_pas_les_paroles() {
        let transcript = Transcript {
            text: "le code est 1234".to_owned(),
            language: None,
        };
        assert!(!format!("{transcript:?}").contains("1234"));
    }

    /// Le core lancera ces futurs sur un runtime multifil (M-TYPES-SEND).
    #[test]
    fn les_futurs_sont_send() {
        fn send<T: Send>(_: T) {}
        let client = Client::new("localhost:1");
        send(client.describe());
        send(client.transcribe("fr", mpsc::channel(1).1, |_| {}));
        send(client.detect(&[], mpsc::channel(1).1));
        let options = SynthesizeOptions::default();
        send(client.synthesize("", &options, mpsc::channel(1).0));
    }
}
