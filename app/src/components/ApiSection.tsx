import { useEffect, useState } from "react";
import { invoke } from "../lib/invoke";
import { openExternal } from "../lib/plaza";
import { Block, Btn, Group, ListItem, TextInput, Toggle } from "../trm";
import { t } from "../i18n/t";

/** MCP 客户端配置里使用的服务名。 */
const SERVER_NAME = "gpt-sovits-fabric";
const DOCS_URL = "https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/blob/main/docs/api-v1.md";
const PORT_MIN = 1024;
const PORT_MAX = 65535;

type OpenAiStatus = {
  enabled: boolean;
  port: number;
  running: boolean;
  url: string;
  api_key: string | null;
  error: "port_in_use" | "port_invalid" | "start_failed" | null;
};

const ERROR_TEXT: Record<NonNullable<OpenAiStatus["error"]>, () => string> = {
  port_in_use: () => t("api.openaiError.port_in_use"),
  port_invalid: () => t("api.openaiError.port_invalid"),
  start_failed: () => t("api.openaiError.start_failed"),
};

const validPort =(text: string) => {
  const port = Number(text);
  return Number.isInteger(port) && port >= PORT_MIN && port <= PORT_MAX ? port : null;
};

/** 「其他」页的 API 与 MCP：让 AI 助手和其他软件调用本机已安装的音色。 */
export function ApiSection() {
  const [path, setPath] = useState<string | null>(null);
  const [copied, setCopied] = useState<"mcp" | "url" | "key" | null>(null);
  const [openai, setOpenai] = useState<OpenAiStatus | null>(null);
  const [portText, setPortText] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    invoke<string | null>("api_mcp_path").then(setPath).catch(() => setPath(null));
    invoke<OpenAiStatus>("openai_api_status")
      .then((s) => {
        setOpenai(s);
        setPortText(String(s.port));
      })
      .catch(() => setOpenai(null));
  }, []);

  const copy = async (kind: "mcp" | "url" | "key", text: string) => {
    await navigator.clipboard.writeText(text);
    setCopied(kind);
  };
  const copyConfig = () => {
    if (!path) return;
    const config = { mcpServers: { [SERVER_NAME]: { command: path.split("\\").join("/") } } };
    void copy("mcp", JSON.stringify(config, null, 2));
  };
  const applyOpenai = async (enabled: boolean, port: number) => {
    setBusy(true);
    try {
      const s = await invoke<OpenAiStatus>("openai_api_set", { enabled, port });
      setOpenai(s);
      setPortText(String(s.port));
    } finally {
      setBusy(false);
    }
  };
  const commitPort = () => {
    if (!openai) return;
    const port = validPort(portText);
    if (port === null) {
      setPortText(String(openai.port));
      return;
    }
    if (port !== openai.port) void applyOpenai(openai.enabled, port);
  };

  const openaiDesc = () => {
    if (!openai) return t("api.openaiMissing");
    if (copied === "url") return t("s.sumCopied");
    if (openai.error) return ERROR_TEXT[openai.error]();
    return openai.running ? openai.url : undefined;
  };

  return (
    <Block id="more-api" title={t("api.title")}>
      <Group>
        <ListItem
          title={t("api.mcp")}
          desc={copied === "mcp" ? t("s.sumCopied") : path ?? t("api.mcpMissing")}
          right={<Btn disabled={!path} onClick={copyConfig}>{t("api.copyConfig")}</Btn>}
        />
        <ListItem title={t("api.tools")} desc={t("apiTools.gsv")} />
        <ListItem
          title={t("api.openai")}
          desc={openaiDesc()}
          right={
            <>
              <Btn disabled={!openai?.running} onClick={() => openai && void copy("url", openai.url)}>
                {t("api.copyUrl")}
              </Btn>
              <Toggle
                look="compact"
                label={openai?.enabled ? t("api.openaiOn") : t("api.openaiOff")}
                checked={openai?.enabled ?? false}
                disabled={!openai || busy}
                onChange={(v) => openai && void applyOpenai(v, openai.port)}
              />
            </>
          }
        />
        {openai?.enabled && openai.api_key && (
          <ListItem
            title={t("s.openaiApiKey")}
            desc={copied === "key" ? t("s.sumCopied") : openai.api_key}
            right={<Btn onClick={() => void copy("key", openai.api_key!)}>{t("s.openaiCopyKey")}</Btn>}
          />
        )}
        <ListItem
          title={t("api.openaiPort")}
          right={
            <TextInput
              type="number"
              look="compact"
              fit
              min={PORT_MIN}
              max={PORT_MAX}
              value={portText}
              invalid={openai !== null && validPort(portText) === null}
              disabled={!openai || busy}
              aria-label={t("api.openaiPort")}
              onChange={setPortText}
              onBlur={commitPort}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitPort();
              }}
            />
          }
        />
        <ListItem
          title={t("api.docs")}
          right={<Btn onClick={() => void openExternal(DOCS_URL)}>{t("s.65fc81e161")}</Btn>}
        />
      </Group>
    </Block>
  );
}
