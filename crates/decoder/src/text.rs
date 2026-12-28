//! Texte d'un PDF, lu ici plutôt que dans AlbertOS : ce programme n'a ni réseau, ni réglages.

use std::panic::catch_unwind;

use albertos_link::media::Input;

/// Octets de texte rendus au plus.
const MOST: usize = 1024 * 1024;

pub fn extract(input: &Input) -> Result<String, String> {
    let Input::File { path } = input else {
        return Err("seul un fichier a un texte".to_owned());
    };
    let path = path.clone();
    // La bibliothèque s'arrête net devant certains fichiers mal faits.
    let read = catch_unwind(move || pdf_extract::extract_text(path));
    let text = read.map_err(|_panic| "PDF illisible".to_owned())?;
    let mut text = text.map_err(|error| error.to_string())?;
    if text.len() > MOST {
        let end = (0..=MOST).rev().find(|end| text.is_char_boundary(*end));
        text.truncate(end.unwrap_or(0));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_pdf_donne_son_texte() {
        let file = |path: &str| Input::File {
            path: path.to_owned(),
        };
        let known = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/essais/nombre.pdf");
        assert_eq!(extract(&file(known)).unwrap().trim(), "Le nombre est 83");
        let wrong = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/essais/nombre.jpg");
        extract(&file(wrong)).unwrap_err();
    }
}
