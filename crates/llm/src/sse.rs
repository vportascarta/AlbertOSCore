use albertos_core::Error;
use albertos_i18n::tr;

/// Taille maximale d'un événement : une réponse sans fin de ligne est fautive.
const MAX_EVENT: usize = 4 * 1024 * 1024;

/// Découpe un flux « server-sent events » en données d'événements.
#[derive(Debug, Default)]
pub(crate) struct Decoder {
    pending: Vec<u8>,
}

impl Decoder {
    /// Ajoute des octets et rend les lignes `data:` devenues complètes.
    ///
    /// Les API visées tiennent chaque événement sur une seule ligne `data:`.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, Error> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        // On ne coupe qu'aux fins de ligne : un caractère accentué reste entier.
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(data) = line.strip_prefix("data:") {
                events.push(data.trim().to_owned());
            }
        }
        if self.pending.len() > MAX_EVENT {
            return Err(Error::provider(tr!(
                "Le service envoie une réponse démesurée"
            )));
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_flux_piege_ne_l_arrete_pas() {
        albertos_hostile::feed(
            &[b"data: {\"a\":\"\xc3\xa9\"}\r\n\r\nevent: x\ndata:[DONE]\n\n"],
            |wire| {
                let mut decoder = Decoder::default();
                for part in wire.chunks(7) {
                    drop(decoder.push(part));
                }
            },
        );
    }

    #[test]
    fn recolle_les_morceaux() {
        let wire = ": commentaire\r\ndata: {\"a\":\"été\"}\r\n\r\nevent: x\ndata:[DONE]\n\n";
        for size in 1..wire.len() {
            let mut decoder = Decoder::default();
            let events: Vec<String> = wire
                .as_bytes()
                .chunks(size)
                .flat_map(|chunk| decoder.push(chunk).unwrap())
                .collect();
            assert_eq!(events, ["{\"a\":\"été\"}", "[DONE]"], "blocs de {size}");
        }
    }
}
