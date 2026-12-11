# Emogif

**Des GIFs aussi rapides que des emojis.** Maintiens un bouton de la souris : une roue d'émotions apparaît. Vise une émotion, puis un GIF, relâche : le GIF est collé là où tu écris (Discord, Teams, Slack, navigateur...).

Tes GIFs, rangés dans tes dossiers. Aucune banque de GIFs en ligne, aucun compte, aucun service tiers.

- Application Windows légère, écrite en Rust (un seul `.exe` d'environ 700 Ko).
- GIFs animés conservés : ils sont collés comme des fichiers.
- Entièrement personnalisable : un dossier = une émotion, et tu y mets les GIFs que tu veux.

## Installation

1. Télécharge `emogif.exe` dans la [dernière release](../../releases/latest).
2. Place-le où tu veux, par exemple `%LOCALAPPDATA%\Programs\Emogif\`, puis lance-le.
3. Une icône 😂 apparaît près de l'horloge. Coche **Lancer au démarrage de Windows** dans son menu si tu veux.

Au premier lancement, Emogif crée ta bibliothèque dans `%USERPROFILE%\Emogif`, avec 8 émotions d'exemple.

> Windows peut afficher « Windows a protégé votre ordinateur » pour une application récente : c'est l'avertissement SmartScreen, qui s'atténue avec le temps. Voir [Vérifier un téléchargement](#vérifier-un-téléchargement).

## Utilisation

| Geste | Effet |
|---|---|
| Maintenir **Mouse5** (bouton latéral « avancer ») | ouvre la roue autour de la souris |
| Viser une émotion | sa couronne de GIFs apparaît |
| Continuer vers l'extérieur, viser un GIF | il s'agrandit et s'anime |
| **Relâcher** sur un GIF | colle ce GIF |
| Relâcher sur une émotion | colle le dernier GIF utilisé pour cette émotion |
| Revenir vers le centre | rechoisir l'émotion |
| Molette | page de GIFs suivante (8 par page) |
| Appui bref sur le bouton | la roue reste ouverte : choisir au clic |
| Clic droit, Échap, clic au centre | annuler |
| Touches 1 à 8 | GIF n de l'émotion survolée, sinon émotion n |

Le premier GIF d'une émotion est dans l'axe : un geste tout droit vers l'extérieur le sélectionne. Les suivants alternent à droite et à gauche.

**Hors d'une zone de texte**, le centre de la roue devient orange : le GIF est **copié** au lieu d'être collé (« GIF copié — Ctrl+V pour coller »). Voir `outside_text` ci-dessous.

## Ta bibliothèque

```
%USERPROFILE%\Emogif\
  emogif.toml
  1_😂 Rire\
     chat-qui-rit.gif
     mort-de-rire.gif
  2_😍 Amour\
  3_🔥 Hype\
  ...
```

- **Un dossier = une émotion.** Son nom est `[numéro_]emoji libellé`. Le numéro, facultatif et non affiché, fixe l'ordre autour de la roue : 1 en haut, puis dans le sens horaire.
- **8 émotions maximum** affichées.
- **Ajoute ou retire des GIFs** quand tu veux : la roue relit les dossiers à chaque ouverture.
- **Ajouter un GIF depuis le navigateur** : clic droit sur le GIF, puis « Copier l'image » ou « Copier l'adresse de l'image ». Ensuite, dans le menu de l'icône Emogif : **Ajouter le GIF copié dans ▸ 😂 Rire**. Emogif télécharge le fichier et vérifie que c'est bien un GIF (les WebP et MP4 sont refusés). Ça marche aussi avec un fichier copié dans l'Explorateur.

## Configuration

`%USERPROFILE%\Emogif\emogif.toml`, accessible aussi par le menu **Modifier la configuration** :

```toml
# Bouton ou raccourci à MAINTENIR pour ouvrir la roue.
# "Mouse5", "Mouse4", "MiddleClick", "Ctrl+Shift+G", "Alt+Q", "F13"...
trigger = "Mouse5"

# Hors d'une zone de texte :
#   "copy"        la roue s'ouvre, le GIF est copié (Ctrl+V pour le coller)
#   "passthrough" la roue ne s'ouvre pas, le bouton garde son rôle normal
#   "paste"       pas de détection, on colle toujours
outside_text = "copy"
```

## Ce que fait Emogif sur ton PC

Emogif fait des choses qu'un antivirus surveille. Voici lesquelles, et pourquoi :

| Action | Pourquoi |
|---|---|
| Intercepte le bouton de souris ou le raccourci choisi (hook bas niveau) | ouvrir la roue ; les autres touches et clics passent sans être lus ni enregistrés |
| Simule Ctrl+V | coller le GIF |
| Utilise le presse-papier | y placer le GIF le temps du collage, puis **restaurer** ton contenu précédent |
| Interroge l'accessibilité Windows (UI Automation) | savoir si le curseur est dans une zone de texte |
| Télécharge un fichier | uniquement quand tu cliques sur « Ajouter le GIF copié », depuis l'URL que tu as copiée |
| Écrit dans `HKCU\...\Run` | uniquement si tu coches « Lancer au démarrage de Windows » |

- **Aucun droit administrateur**, aucune télémétrie, aucune connexion réseau en dehors de l'ajout de GIF que tu demandes.
- Les données d'Emogif restent dans `%USERPROFILE%\Emogif` : tes GIFs, `emogif.toml`, et `.emogif\recent.toml`, la liste des derniers GIFs utilisés.

**Limite :** Windows interdit de simuler des frappes vers une application lancée en administrateur. Dans ce cas, fais Ctrl+V toi-même.

## Vérifier un téléchargement

Les releases sont compilées par GitHub Actions à partir de ce dépôt ([workflow](.github/workflows/release.yml)), avec une attestation de provenance. Avec la [CLI GitHub](https://cli.github.com/) :

```powershell
gh attestation verify emogif.exe --repo <propriétaire>/<dépôt>
```

Les sommes SHA-256 sont dans `SHA256SUMS.txt` de chaque release :

```powershell
Get-FileHash emogif.exe -Algorithm SHA256
```

## Compiler soi-même

Prérequis :
- [Rust](https://rustup.rs) ;
- Visual Studio Build Tools, avec l'option « Développement Desktop en C++ ».

```powershell
cd emogif
cargo build --release
.\target\release\emogif.exe
```

Options pour le développement :

| Option | Effet |
|---|---|
| `--library <dossier>` | utiliser une autre bibliothèque |
| `--probe 20` | afficher chaque seconde, pendant 20 s, si le curseur est dans une zone de texte |
| `--snapshot roue.bmp --hover 2 --gif 1` | dessiner la roue dans une image, sans l'afficher |

Lancé depuis un terminal, Emogif y écrit son journal.

Structure de `emogif/src` :

| Fichier | Rôle |
|---|---|
| `hook.rs` | interception du déclencheur |
| `overlay.rs` | fenêtre et logique de la roue |
| `render.rs` | dessin Direct2D |
| `wheel.rs` | géométrie |
| `paste.rs` | presse-papier et collage |
| `focus.rs` | détection de zone de texte |
| `media.rs`, `decoder.rs` | décodage des GIFs |
| `library.rs` | lecture des dossiers |
| `importer.rs` | ajout depuis le presse-papier |
| `tray.rs` | icône et menu |
| `startup.rs` | lancement au démarrage |
| `config.rs` | configuration |

## Licence

[MIT](LICENSE)
