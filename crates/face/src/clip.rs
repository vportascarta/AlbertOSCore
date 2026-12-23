use std::sync::LazyLock;

use crate::shape::Eye;

/// Pas entre deux poses enregistrées.
const STEP: f32 = 20.0;
/// Nombres par pose : dix par œil.
const POSE: usize = 20;

/// Expression enregistrée : une pose toutes les 20 ms.
#[derive(Debug)]
pub(crate) struct Clip {
    poses: Vec<[Eye; 2]>,
}

/// Dans l'ordre d'`EXPRESSIONS`, dans `scripts/vendor-face.py`.
static CLIPS: LazyLock<Vec<Clip>> = LazyLock::new(|| {
    let mut bytes = include_bytes!("clips.bin").as_slice();
    let mut clips = Vec::new();
    while let Some((count, rest)) = bytes.split_first_chunk() {
        let size = usize::from(u16::from_le_bytes(*count)) * POSE * 2;
        let (data, rest) = rest.split_at(size);
        let numbers: Vec<f32> = data
            .as_chunks()
            .0
            .iter()
            .map(|pair| f32::from(i16::from_le_bytes(*pair)))
            .collect();
        let poses = numbers.as_chunks::<POSE>().0.iter().map(|pose| {
            let (left, right) = pose.split_at(POSE / 2);
            [Eye::decode(left), Eye::decode(right)]
        });
        clips.push(Clip {
            poses: poses.collect(),
        });
        bytes = rest;
    }
    clips
});

macro_rules! clips {
    ($($index:literal $name:ident),+ $(,)?) => {
        $(pub(crate) fn $name() -> &'static Clip {
            &CLIPS[$index]
        })+
    };
}

clips!(0 idle, 1 bored, 3 success, 4 failure, 5 surprise, 7 sleep, 8 wake, 9 wink);

impl Clip {
    /// Durée en millisecondes.
    pub(crate) fn length(&self) -> f32 {
        self.poses.iter().skip(1).fold(0.0, |sum, _| sum + STEP)
    }

    /// Pose à `elapsed` millisecondes du début ; la dernière tient ensuite.
    pub(crate) fn pose(&self, elapsed: f32) -> [Eye; 2] {
        let position = (elapsed / STEP).clamp(0.0, self.length() / STEP);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "borné entre zéro et le nombre de poses"
        )]
        let index = position as usize;
        let first = &self.poses[index];
        let next = self.poses.get(index + 1).unwrap_or(first);
        let share = position.fract();
        [first[0].mix(&next[0], share), first[1].mix(&next[1], share)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_toutes_les_expressions() {
        assert_eq!(CLIPS.len(), 11);
        assert!(CLIPS.iter().all(|clip| !clip.poses.is_empty()));
        // Durées de l'original : 2 s de joie, 2,8 s de tristesse.
        assert!((success().length() - 2_000.0).abs() < 1.0);
        assert!((failure().length() - 2_800.0).abs() < 1.0);
    }
}
