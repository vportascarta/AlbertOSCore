//! Ce que les modules, l'écran et l'assistant partagent pour les médias.

use crate::catalog::Catalog;
use crate::decoder::Decoder;
use crate::player::Player;

/// Décodeur, lecteur et sources de l'appareil. Les clones désignent les mêmes.
#[derive(Debug, Clone)]
pub struct Studio {
    /// Tire une image ou une description d'un média.
    pub decoder: Decoder,
    /// Tient ce qui est ouvert dans la page Média.
    pub player: Player,
    /// Réunit les sources.
    pub catalog: Catalog,
}
