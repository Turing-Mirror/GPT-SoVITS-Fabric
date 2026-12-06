<div align="center">

<!-- lang-nav -->
[简体中文](../../README.md)　　[繁體中文](./README_zh-TW.md)　　[English](./README_en.md)　　[日本語](./README_ja.md)　　[한국어](./README_ko.md)　　[Español](./README_es.md)　　Français　　[Русский](./README_ru.md)
<!-- lang-nav -->

<p><img src="images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric est un logiciel de synthèse vocale pour Windows développé à partir de [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS).<br>La synthèse, la gestion des personnages, l’annotation et l’entraînement s’effectuent dans un même client. Après l’installation, il suffit de suivre les instructions pour commencer à l’utiliser.

**[Télécharger pour Windows](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[Site officiel](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[Versions publiées](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## Fonctionnalités principales

### Synthèse vocale

Sélectionnez un personnage et un extrait audio de référence de 3 à 10 secondes, puis saisissez le texte à synthétiser. Le logiciel prend en charge la synthèse individuelle et par lots, la sortie en continu et l’ajout d’extraits de référence supplémentaires pour mélanger les timbres de voix. Les paramètres courants peuvent être enregistrés pour chaque personnage et les résultats peuvent être exportés au format WAV ou FLAC.

### Moteurs d’inférence

Par défaut, l’inférence utilise CUDA ou le processeur et prend en charge les personnages des séries GPT-SoVITS v1 à v5. Vous pouvez également télécharger les ressources Vulkan pour synthétiser des voix en chinois et en japonais avec v5turbo via [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp).

### Bibliothèque de personnages

Chaque personnage comprend les poids SoVITS et GPT, des extraits audio de référence, des annotations, une image de couverture et des paramètres recommandés, le tout étant géré dans un seul pack de personnage. Les packs peuvent être importés, et plusieurs packs peuvent être exportés en une seule opération. Les informations, la couverture et les poids peuvent être modifiés dans le logiciel.

### Annotation et entraînement

Avant l’enregistrement, l’éditeur d’annotations vérifie les fichiers audio manquants, les textes vides, les entrées en double et les étiquettes de langue. La séparation vocale, le découpage audio et la transcription automatique permettent de préparer les données d’entraînement. Le processus d’entraînement couvre toutes les étapes, de la préparation des données à l’ajustement fin de SoVITS et GPT. Plusieurs tâches peuvent être mises en file d’attente et reprises après une interruption.

### Ressources de la communauté

La page de la communauté permet de parcourir et de télécharger des packs de personnages, des ressources du moteur, des modèles de base et des modèles de séparation vocale. Les téléchargements peuvent utiliser plusieurs threads et reprendre après une interruption. Connectez-vous à votre compte TRM pour soumettre vos propres personnages.

### API locale et MCP

Le logiciel comprend un service en arrière-plan et `gpt-sovits-fabric-mcp.exe`. Les programmes locaux et les clients compatibles avec MCP peuvent consulter les personnages et lancer une synthèse. Pour plus de détails, consultez [API v1](../api-v1.md).

## Démarrage rapide

1. Installez GPT-SoVITS Fabric. Au premier lancement, suivez les instructions pour télécharger l’environnement d’exécution et les ressources du moteur. Choisissez la version CUDA pour une carte graphique NVIDIA et la version CPU pour les autres cartes graphiques.
2. Téléchargez un pack de personnage depuis « Communauté » ou importez un pack local dans « Modèles ».
3. Ouvrez « Synthèse », sélectionnez un personnage et un extrait audio de référence, saisissez le texte, puis lancez la synthèse.

## Communauté

| Plateforme | Compte |
| --- | --- |
| Bilibili | [Turing Mirror](https://space.bilibili.com/3546871148579062) |
| Douyin | [Turing Mirror](https://v.douyin.com/6NxXcrKK9cc) |
| Xiaohongshu | [Turing Mirror](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [Turing Mirror](https://www.youtube.com/@TuringMirror) |
| Groupe QQ | Communauté Turing Mirror, numéro du groupe 1077458748 |

<details>
<summary>Code QR du groupe QQ</summary>
<br>
<img src="../../app/src/assets/qq_group.jpg" alt="Code QR du groupe QQ" width="200">
</details>

## Développement

<details>
<summary>Architecture, développement et tests</summary>

### Architecture

L’interface de bureau repose sur Tauri, Rust et React, tandis que l’inférence et l’entraînement s’exécutent dans des processus en arrière-plan. Un worker Python intégré assure l’inférence CUDA, l’entraînement et la séparation vocale. Un service gsv.cpp local assure l’inférence Vulkan. L’interface de bureau et l’API locale partagent le même flux de tâches.

```text
GPT-SoVITS Fabric.exe (Tauri + Rust + React, client de bureau et API locale)
    ├─ CUDA, entraînement, séparation  →  Runtime (Python 3.12, PyTorch 2.7.1) + tools/*_worker.py
    └─ Synthèse Vulkan                →  gsv_server.exe (gsv.cpp, compatible avec v5turbo)
```

L’interface web Gradio du projet d’origine est conservée dans le logiciel et peut être lancée depuis la page « Plus ».

### Prérequis

Le développement nécessite Windows 10 ou 11, Node.js 20 ou une version ultérieure, Rust Stable (x86_64-pc-windows-msvc), les outils de génération Visual Studio pour C++, WebView2 et Python 3.12 ou une version ultérieure pour exécuter les scripts de compilation.

### Développement et tests

Les étapes de compilation, le dépannage et les conventions de conception sont décrits dans [Développement sous Windows v1](../development-v1.md) et le [journal des décisions de conception](../DECISIONS.md). Pour la création des paquets et la publication des versions, consultez le [guide de publication](../release.md).

```bash
cd app && npm test                            # Tests unitaires du frontend
cd app/src-tauri && cargo test --locked --lib # Tests unitaires Rust
cd app && npm run dev                         # Aperçu de l’interface dans le navigateur uniquement
```

</details>

## Licence et autorisation d’utilisation des voix

Le code source est distribué sous [licence MIT](../../app/src-tauri/engine-payload/LICENSE). Les poids des modèles, les packs de personnages et les ressources tierces sont soumis à leurs licences respectives. Avant d’utiliser la voix d’une personne pour l’entraînement ou la synthèse, obtenez son autorisation.

## Remerciements

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) fournit les modèles acoustiques principaux et les fondations du projet.
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) fournit le moteur d’inférence Vulkan.
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric) fournit les bases de l’architecture et de l’interface de bureau.
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI) et [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui) fournissent les moteurs et les modèles de séparation vocale.
- [FFmpeg](https://github.com/FFmpeg/FFmpeg) et [audio-slicer](https://github.com/openvpi/audio-slicer) fournissent les fonctions de traitement et de découpage audio.
