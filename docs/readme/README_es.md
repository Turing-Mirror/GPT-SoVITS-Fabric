<div align="center">

<!-- lang-nav -->
[简体中文](../../README.md)　　[繁體中文](./README_zh-TW.md)　　[English](./README_en.md)　　[日本語](./README_ja.md)　　[한국어](./README_ko.md)　　Español　　[Français](./README_fr.md)　　[Русский](./README_ru.md)
<!-- lang-nav -->

<p><img src="images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric es una aplicación de síntesis de voz para Windows desarrollada a partir de [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS).<br>La síntesis, la gestión de personajes, la anotación y el entrenamiento se realizan en un mismo cliente. Tras la instalación, basta con seguir las indicaciones para empezar a utilizarlo.

**[Descargar para Windows](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[Sitio web oficial](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[Versiones publicadas](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## Funciones principales

### Síntesis de voz

Seleccione un personaje y un audio de referencia de entre 3 y 10 segundos e introduzca el texto para sintetizar la voz. La aplicación permite la síntesis individual y por lotes, la salida en streaming y el uso de audios de referencia adicionales para combinar timbres de voz. Los parámetros habituales se pueden guardar para cada personaje y los resultados se pueden exportar en WAV o FLAC.

### Motores de inferencia

De forma predeterminada, la inferencia se ejecuta con CUDA o en la CPU y admite personajes de las series GPT-SoVITS v1 a v5. También puede descargar los recursos de Vulkan para sintetizar voz en chino y japonés con v5turbo mediante [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp).

### Biblioteca de personajes

Cada personaje incluye los pesos de SoVITS y GPT, audios de referencia, anotaciones, una imagen de portada y parámetros recomendados, que se gestionan como un único paquete de personaje. Los paquetes se pueden importar y se pueden exportar varios a la vez. La información, la portada y los pesos se pueden modificar en la aplicación.

### Anotación y entrenamiento

Antes de guardar, el editor de anotaciones comprueba si faltan audios, si hay textos vacíos o entradas duplicadas y revisa las etiquetas de idioma. La separación de voz, la segmentación de audio y la transcripción automática permiten organizar el material de entrenamiento. El proceso de entrenamiento abarca todos los pasos, desde la preparación del material hasta el ajuste fino de SoVITS y GPT. Se pueden poner varias tareas en cola y reanudarlas tras una interrupción.

### Recursos de la comunidad

En la página de la comunidad puede explorar y descargar paquetes de personajes, recursos del motor, modelos base y modelos de separación de voz. Las descargas admiten varios hilos y se pueden reanudar tras una interrupción. Inicie sesión con su cuenta TRM para enviar sus propios personajes.

### API local y MCP

La aplicación incluye un servicio en segundo plano y `gpt-sovits-fabric-mcp.exe`. Los programas locales y los clientes compatibles con MCP pueden consultar los personajes e iniciar la síntesis. Consulte [API v1](../api-v1.md) para obtener más información.

## Inicio rápido

1. Instale GPT-SoVITS Fabric. En el primer inicio, siga las indicaciones para descargar el entorno de ejecución y los recursos del motor. Seleccione la versión CUDA si tiene una tarjeta gráfica NVIDIA y la versión CPU para otras tarjetas gráficas.
2. Descargue un paquete de personaje desde «Comunidad» o importe un paquete local en «Modelos».
3. Abra «Síntesis», seleccione un personaje y un audio de referencia, introduzca el texto e inicie la síntesis.

## Comunidad

| Plataforma | Cuenta |
| --- | --- |
| Bilibili | [Turing Mirror](https://space.bilibili.com/3546871148579062) |
| Douyin | [Turing Mirror](https://v.douyin.com/6NxXcrKK9cc) |
| Xiaohongshu | [Turing Mirror](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [Turing Mirror](https://www.youtube.com/@TuringMirror) |
| Grupo de QQ | Comunidad de Turing Mirror, número de grupo 1077458748 |

<details>
<summary>Código QR del grupo de QQ</summary>
<br>
<img src="../../app/src/assets/qq_group.jpg" alt="Código QR del grupo de QQ" width="200">
</details>

## Desarrollo

<details>
<summary>Arquitectura, desarrollo y pruebas</summary>

### Arquitectura

La capa de escritorio utiliza Tauri, Rust y React, mientras que la inferencia y el entrenamiento se ejecutan en procesos en segundo plano. Un worker de Python integrado se encarga de la inferencia con CUDA, el entrenamiento y la separación de voz. Un servicio local de gsv.cpp realiza la inferencia con Vulkan. La interfaz de escritorio y la API local comparten el mismo flujo de tareas.

```text
GPT-SoVITS Fabric.exe (Tauri + Rust + React, cliente de escritorio y API local)
    ├─ CUDA, entrenamiento, separación  →  Runtime (Python 3.12, PyTorch 2.7.1) + tools/*_worker.py
    └─ Síntesis con Vulkan              →  gsv_server.exe (gsv.cpp, compatible con v5turbo)
```

La interfaz web de Gradio del proyecto original se conserva en el paquete y se puede iniciar desde la página «Más».

### Requisitos del entorno

El desarrollo requiere Windows 10 u 11, Node.js 20 o posterior, Rust Stable (x86_64-pc-windows-msvc), las herramientas de compilación de Visual Studio para C++, WebView2 y Python 3.12 o posterior para ejecutar los scripts de compilación.

### Desarrollo y pruebas

Los pasos de compilación, la resolución de problemas y las convenciones de diseño se describen en [Desarrollo en Windows v1](../development-v1.md) y en el [Registro de decisiones de diseño](../DECISIONS.md). Para el empaquetado y la publicación de versiones, consulte la [Guía de publicación](../release.md).

```bash
cd app && npm test                            # Pruebas unitarias del frontend
cd app/src-tauri && cargo test --locked --lib # Pruebas unitarias de Rust
cd app && npm run dev                         # Vista previa de la interfaz solo en el navegador
```

</details>

## Licencia y autorización para el uso de voces

El código fuente se distribuye bajo la [licencia MIT](../../app/src-tauri/engine-payload/LICENSE). Los pesos de los modelos, los paquetes de personajes y los recursos de terceros están sujetos a sus respectivas licencias. Antes de utilizar la voz de otra persona para el entrenamiento o la síntesis, obtenga su autorización.

## Agradecimientos

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) proporciona los modelos acústicos principales y la base del proyecto.
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) proporciona el motor de inferencia con Vulkan.
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric) proporciona la base de la arquitectura y la interfaz de escritorio.
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI) y [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui) proporcionan los motores y modelos de separación de voz.
- [FFmpeg](https://github.com/FFmpeg/FFmpeg) y [audio-slicer](https://github.com/openvpi/audio-slicer) proporcionan las funciones de procesamiento y segmentación de audio.
