/** 设置页「致谢」：与 README 的致谢一致，按用途分组。名称是专有名词，不翻译。 */
export type CreditGroup = { titleKey: string; items: { name: string; url: string }[] };

export const CREDITS: CreditGroup[] = [
  {
    titleKey: "credits.core",
    items: [
      { name: "GPT-SoVITS", url: "https://github.com/RVC-Boss/GPT-SoVITS" },
    ],
  },
  {
    titleKey: "credits.vulkan",
    items: [
      { name: "gsv.cpp", url: "https://github.com/KakaruHayate/gsv.cpp" },
    ],
  },
  {
    titleKey: "credits.desktop",
    items: [
      { name: "RVC Fabric", url: "https://github.com/Turing-Mirror/RVC-Fabric" },
    ],
  },
  {
    titleKey: "credits.separation",
    items: [
      { name: "PyMSS", url: "https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI" },
      { name: "Ultimate Vocal Remover", url: "https://github.com/Anjok07/ultimatevocalremovergui" },
    ],
  },
  {
    titleKey: "credits.audio",
    items: [
      { name: "FFmpeg", url: "https://github.com/FFmpeg/FFmpeg" },
      { name: "audio-slicer", url: "https://github.com/openvpi/audio-slicer" },
    ],
  },
];
