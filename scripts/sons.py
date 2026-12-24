#!/usr/bin/env python3
"""Refait les sons d'AlbertOS dans crates/core/sounds, sans rien d'autre que Python.

Les mélodies et le timbre sont écrits ici : aucun enregistrement n'est repris. Les
sons produits sont dans le domaine public (CC0 1.0).
"""
import array, math, sys, wave
from pathlib import Path

RATE = 44_100
NOTES = {name: index for index, name in enumerate("C C# D D# E F F# G G# A A# B".split())}


def pitch(note):
    """Fréquence de « A4 », « F#5 »…"""
    return 440 * 2 ** ((NOTES[note[:-1]] + 12 * int(note[-1]) - 57) / 12)


def mallet(note, length, bright, body=0.0):
    """Lame frappée : la fondamentale dure, les partiels hauts s'éteignent vite."""
    base = pitch(note)
    # Rapport à la fondamentale, force, vitesse d'extinction.
    partials = [(1, 1, 1), (2, 0.18, 1.8), (3.93, 0.42 * bright, 4.5), (9.4, 0.12 * bright, 12), (0.5, body, 1.3)]
    for index in range(int(RATE * length)):
        time = index / RATE
        attack = min(1, time / 0.003)
        yield attack * sum(
            force * math.exp(-5.5 * speed * time / length) * math.sin(2 * math.pi * base * ratio * time)
            for ratio, force, speed in partials
        )


def write(path, total, strikes, peak):
    """Mélange des notes (moment, note, durée, force, éclat, corps) et les enregistre."""
    mix = [0.0] * int(RATE * total)
    for start, note, length, force, bright, body in strikes:
        offset = int(RATE * start)
        for index, value in enumerate(mallet(note, length, bright, body)):
            if offset + index < len(mix):
                mix[offset + index] += force * value
    # Fin en fondu : le son peut se répéter sans claquer.
    fade = int(RATE * 0.05)
    for index in range(fade):
        mix[-1 - index] *= index / fade
    loudest = max(map(abs, mix))
    samples = array.array("h", (round(value / loudest * peak * 32767) for value in mix))
    if sys.byteorder == "big":
        samples.byteswap()
    with wave.open(str(path), "wb") as file:
        file.setnchannels(1)
        file.setsampwidth(2)
        file.setframerate(RATE)
        file.writeframes(samples.tobytes())
    print(f"{path.name} : {total} s")


folder = Path(__file__).resolve().parent.parent / "crates/core/sounds"

# Vive et insistante sans être dure : trois vagues qui montent, puis une réponse.
step = 0.15
tune = ["D5", "A5", "F#5", "E5", "B5", "G5", "F#5", "D6", "A5"]
write(folder / "alarm.wav", 2.2, [
    (index * step, note, 0.75, 1.0 if index % 3 == 0 else 0.8, 1.0, 0.25) for index, note in enumerate(tune)
] + [(1.42, "D6", 0.7, 0.7, 0.8, 0.2), (1.42, "F#5", 0.7, 0.6, 0.6, 0.2)], 0.8)

# Discrète : trois notes douces, la dernière reste en l'air.
write(folder / "notification.wav", 1.6, [
    (0.00, "G4", 0.8, 0.7, 0.35, 0.15), (0.13, "D5", 0.9, 0.85, 0.35, 0.1), (0.28, "B5", 1.3, 0.7, 0.3, 0.0),
], 0.6)

# Deux pas vers le bas, dans le grave : on comprend sans sursauter.
write(folder / "error.wav", 1.1, [
    (0.00, "D#4", 0.5, 0.9, 0.5, 0.5), (0.17, "C4", 0.5, 0.95, 0.45, 0.55), (0.36, "G#3", 0.74, 1.0, 0.35, 0.6),
], 0.65)

# « À toi » : deux notes brèves qui montent, finies avant que le micro n'écoute.
write(folder / "listen.wav", 0.32, [
    (0.00, "A5", 0.22, 0.8, 0.5, 0.1), (0.09, "E6", 0.23, 0.9, 0.5, 0.0),
], 0.5)

# Réflexion : un battement feutré, assez bas pour s'oublier.
write(folder / "thinking.wav", 0.9, [
    (0.00, "D5", 0.5, 0.8, 0.1, 0.3), (0.22, "F#5", 0.6, 0.6, 0.1, 0.2),
], 0.16)

# Action réussie : un petit élan vers le haut, net.
write(folder / "success.wav", 0.55, [
    (0.00, "E5", 0.3, 0.8, 0.6, 0.2), (0.08, "B5", 0.35, 0.9, 0.6, 0.1), (0.16, "E6", 0.38, 0.7, 0.5, 0.0),
], 0.5)

# Annulation : l'inverse de « à toi », plus sourd.
write(folder / "cancel.wav", 0.42, [
    (0.00, "A5", 0.25, 0.8, 0.3, 0.2), (0.11, "D5", 0.3, 0.9, 0.2, 0.3),
], 0.45)
