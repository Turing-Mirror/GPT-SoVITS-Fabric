import { t } from "../i18n/t";

/** 运行环境变体的显示名。后台和目录给的是代号或单一语言的名字，界面一律按当前语言显示。 */
const VARIANT_KEYS: Record<string, string> = {
  nvidia: "s.4c65a5e25e",
  cpu: "s.runtimeVariantCpu",
};

export function runtimeVariantLabel(id: string | null | undefined): string {
  if (!id) return "";
  const key = VARIANT_KEYS[id];
  return key ? t(key) : id;
}

/** 推荐理由按当前语言现拼，不用后台生成的句子（后台句子是生成时的语言，换语言后不会变）。 */
export function runtimeRecommendReason(variant: string | null | undefined, gpus: string[] | null | undefined): string {
  const gpu = gpus?.[0] ?? "";
  if (!gpu || !variant || variant === "unknown") return t("s.47c37d6efa");
  const key = variant === "nvidia" ? "s.3967a4b124" : "s.provisionCpuReason";
  return t(key).replace("{}", gpu);
}
