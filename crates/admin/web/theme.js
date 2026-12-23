"use strict";
// Suit le thème du système. Chargé avant l'affichage, pour éviter un éclair blanc.
const dark = matchMedia("(prefers-color-scheme: dark)");
const follow = () => document.documentElement.classList.toggle("wa-dark", dark.matches);
dark.addEventListener("change", follow);
follow();
