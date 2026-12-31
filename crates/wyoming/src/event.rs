use albertos_i18n::tr;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::Error;

// Bornes choisies pour qu'un service fautif n'épuise pas la mémoire de l'appareil.
// Les baisser trop refuserait des messages légitimes.

/// Ligne d'en-tête : elle ne porte que le type et deux longueurs.
const MAX_HEADER: u64 = 64 * 1024;
/// Bloc JSON : le plus gros est `info`, qui liste toutes les voix de Piper.
const MAX_DATA: u64 = 4 * 1024 * 1024;
/// Bloc binaire : largement plus qu'une phrase synthétisée envoyée d'un seul bloc.
const MAX_PAYLOAD: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Event {
    pub kind: String,
    pub data: Map<String, Value>,
    pub payload: Vec<u8>,
}

impl Event {
    pub(crate) fn new(kind: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            ..Self::default()
        }
    }

    /// `data` doit être un objet JSON ; les champs nuls sont omis.
    pub(crate) fn with_data(mut self, data: Value) -> Self {
        if let Value::Object(map) = data {
            self.data = map.into_iter().filter(|(_, v)| !v.is_null()).collect();
        }
        self
    }

    pub(crate) fn with_payload(mut self, payload: Vec<u8>) -> Self {
        self.payload = payload;
        self
    }

    pub(crate) fn str_field(&self, name: &str) -> Option<&str> {
        self.data.get(name).and_then(Value::as_str)
    }
}

pub(crate) async fn write_event<W>(writer: &mut W, event: &Event) -> Result<(), Error>
where
    W: AsyncWrite + Unpin,
{
    let data = if event.data.is_empty() {
        Vec::new()
    } else {
        serde_json::to_vec(&event.data)?
    };
    let mut header = json!({ "type": event.kind });
    if !data.is_empty() {
        header["data_length"] = data.len().into();
    }
    if !event.payload.is_empty() {
        header["payload_length"] = event.payload.len().into();
    }
    let mut out = serde_json::to_vec(&header)?;
    out.push(b'\n');
    out.extend_from_slice(&data);
    out.extend_from_slice(&event.payload);
    writer.write_all(&out).await?;
    writer.flush().await?;
    Ok(())
}

/// Lit un message ; retourne `None` quand la connexion se ferme entre deux messages.
pub(crate) async fn read_event<R>(reader: &mut R) -> Result<Option<Event>, Error>
where
    R: AsyncBufRead + Unpin,
{
    let mut line = Vec::new();
    (&mut *reader)
        .take(MAX_HEADER)
        .read_until(b'\n', &mut line)
        .await?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(Error::protocol(tr!("en-tête tronqué ou trop long")));
    }
    let header: Value = serde_json::from_slice(&line)?;
    let kind = header["type"]
        .as_str()
        .ok_or_else(|| Error::protocol(tr!("champ « type » absent")))?
        .to_owned();

    // `data` peut être dans l'en-tête, dans le bloc qui suit, ou les deux.
    let mut data = header["data"].as_object().cloned().unwrap_or_default();
    let extra = read_block(reader, &header, "data_length", MAX_DATA).await?;
    if !extra.is_empty() {
        data.extend(serde_json::from_slice::<Map<String, Value>>(&extra)?);
    }
    let payload = read_block(reader, &header, "payload_length", MAX_PAYLOAD).await?;
    Ok(Some(Event {
        kind,
        data,
        payload,
    }))
}

async fn read_block<R>(
    reader: &mut R,
    header: &Value,
    field: &str,
    max: u64,
) -> Result<Vec<u8>, Error>
where
    R: AsyncBufRead + Unpin,
{
    let length = match &header[field] {
        Value::Null => 0,
        value => value
            .as_u64()
            .ok_or_else(|| Error::protocol(tr!("{field} n'est pas un entier", field)))?,
    };
    if length > max {
        return Err(Error::protocol(tr!(
            "{field} trop grand : {length}",
            field,
            length
        )));
    }
    let length = usize::try_from(length)
        .map_err(|error| Error::protocol(tr!("{field} : {error}", field, error)))?;
    let mut block = vec![0; length];
    reader.read_exact(&mut block).await?;
    Ok(block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_message_piege_ne_l_arrete_pas() {
        let wire = b"{\"type\":\"x\",\"data\":{\"a\":1},\"data_length\":7,\"payload_length\":3}\n{\"b\":2}abc";
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        albertos_hostile::feed(&[wire], |bytes| drop(runtime.block_on(read(bytes))));
    }

    async fn read(bytes: &[u8]) -> Result<Option<Event>, Error> {
        let mut reader = bytes;
        read_event(&mut reader).await
    }

    #[tokio::test]
    async fn aller_retour() {
        let event = Event::new("audio-chunk")
            .with_data(json!({ "rate": 16000, "timestamp": null, "nom": "été" }))
            .with_payload(vec![0, 10, 255, 10]);
        let mut wire = Vec::new();
        write_event(&mut wire, &event).await.unwrap();
        assert_eq!(read(&wire).await.unwrap(), Some(event));
    }

    #[tokio::test]
    async fn fusionne_les_deux_formes_de_data() {
        let wire = b"{\"type\":\"x\",\"data\":{\"a\":1},\"data_length\":7}\n{\"b\":2}";
        let event = read(wire).await.unwrap().unwrap();
        assert_eq!(event.data["a"], 1);
        assert_eq!(event.data["b"], 2);
    }

    #[tokio::test]
    async fn refuse_les_messages_fautifs() {
        assert!(matches!(read(b"").await, Ok(None)));
        read(b"{\"type\":\"x\"}").await.unwrap_err();
        read(b"{\"type\":\"x\",\"payload_length\":999999999}\n")
            .await
            .unwrap_err();
        read(b"{\"type\":\"x\",\"payload_length\":4}\nab")
            .await
            .unwrap_err();
        read(b"pas du json\n").await.unwrap_err();
    }
}
