// Ponte de Configurações › MCP: onde está o servidor MCP do Larafim, como
// ligar um assistente de IA a ele e quais ferramentas ele oferece. O link do
// VS Code e a lista de ferramentas vêm do Rust (`mcp_info`).
import { invoke } from "@tauri-apps/api/core";
import { inTauri, mockEmit } from "./api";
// Alias: o extrator de textos só reconhece a chamada direta com texto fixo;
// aqui o texto vem dos dados de exemplo e as chaves já existem pelo Rust.
import { t as tr } from "./i18n.svelte";

/** Uma ferramenta que o servidor MCP oferece, como o Rust descreve. */
export interface McpFeature {
  /** Nome técnico, o que o assistente chama (`projects_list`). */
  name: string;
  /** Nome para a pessoa, já traduzido pelo Rust. */
  title: string;
  description: string;
  /** `true` = só consulta; `false` = pode mudar arquivos, serviços ou o sistema. */
  read_only: boolean;
}

export interface McpInfo {
  /** Caminho do executável `larafim-mcp`; `null` quando não está instalado. */
  command: string | null;
  /** Só vem quando o app roda com `LARAFIM_HOME` explícito (instância de teste). */
  data_home: string | null;
  features: McpFeature[];
}

/** Resultado da conferência da lista que veio do Rust. */
export interface McpFeatures {
  /** Só as entradas válidas, sem nomes repetidos, na ordem recebida. */
  list: McpFeature[];
  /** Entradas recusadas (campo faltando, tipo errado, nome inválido ou repetido). */
  dropped: number;
  /** `false` quando `features` nem é uma lista: não dá para afirmar nada. */
  ok: boolean;
}

// Nomes de ferramenta do MCP: letras, números, `_`, `-` e `.`, até 128.
const TOOL_NAME = /^[A-Za-z0-9_.-]{1,128}$/;
const text = (v: unknown, max: number): v is string => typeof v === "string" && v.trim() !== "" && v.length <= max;

/**
 * Confere a lista antes de mostrar. A tela só anuncia o que o backend mandou
 * e passou na conferência: uma entrada estranha é descartada, nunca inventada.
 */
export function readFeatures(raw: unknown): McpFeatures {
  if (!Array.isArray(raw)) return { list: [], dropped: 0, ok: false };
  const seen = new Set<string>();
  const list: McpFeature[] = [];
  for (const item of raw) {
    const f = item as Partial<McpFeature> | null;
    const valid =
      f !== null &&
      typeof f === "object" &&
      typeof f.name === "string" &&
      TOOL_NAME.test(f.name) &&
      !seen.has(f.name) &&
      text(f.title, 200) &&
      typeof f.description === "string" &&
      f.description.length <= 2000 &&
      typeof f.read_only === "boolean";
    if (!valid) continue;
    seen.add(f.name!);
    list.push({ name: f.name!, title: f.title!.trim(), description: f.description!.trim(), read_only: f.read_only! });
  }
  return { list, dropped: raw.length - list.length, ok: true };
}

/** Configuração `mcpServers` para clientes que usam esse formato (stdio local). */
export function mcpConfigJson(info: Pick<McpInfo, "command" | "data_home">): string | null {
  if (!info.command) return null;
  const server: { command: string; env?: Record<string, string> } = { command: info.command };
  if (info.data_home) server.env = { LARAFIM_HOME: info.data_home };
  return JSON.stringify({ mcpServers: { larafim: server } }, null, 2);
}

// No navegador: `?mcp=missing` mostra o estado sem executável, `?mcp=test` o
// de uma instância de teste e `?mcp=broken` uma lista que o Rust mandou mal.
// Dados de exemplo; nada abre de verdade.
const mockMode = new URLSearchParams(location.search).get("mcp");
const mockFeatures: McpFeature[] = [
  {
    name: "projects_list",
    title: "Listar projetos",
    description: "Lista os projetos cadastrados, os encontrados nas pastas de projetos e os ignorados.",
    read_only: true,
  },
  {
    name: "services_list",
    title: "Ver serviços",
    description: "Mostra MariaDB, PostgreSQL, Mailpit, S3 e Redis: versão, porta e se estão ligados.",
    read_only: true,
  },
  {
    name: "project_set_online",
    title: "Ligar ou desligar projeto",
    description: "Liga ou desliga um projeto. Pode pedir a permissão de administrador do Windows.",
    read_only: false,
  },
];
const mock = {
  // Como o Rust: título e descrição passam pela tradução ao responder.
  info: async (): Promise<McpInfo> => ({
    command: mockMode === "missing" ? null : "C:\\Users\\voce\\AppData\\Local\\Programs\\Larafim\\larafim-mcp.exe",
    data_home: mockMode === "test" ? "C:\\Users\\voce\\AppData\\Local\\Temp\\larafim-teste" : null,
    features:
      mockMode === "broken"
        ? ([...mockFeatures, { name: "../x", title: "", read_only: "sim" }, mockFeatures[0]] as McpFeature[])
        : (mockCatalog() ?? mockFeatures).map((f) => ({ ...f, title: tr(f.title), description: tr(f.description) })),
  }),
  openVscode: async () => {},
};

// Só no navegador: um catálogo gravado em sessionStorage
// (`larafim:mcp-catalog`, JSON) substitui o exemplo, para testar a tela com a
// lista que o Rust registra.
function mockCatalog(): McpFeature[] | null {
  try {
    const raw = sessionStorage.getItem("larafim:mcp-catalog");
    return raw ? (JSON.parse(raw) as McpFeature[]) : null;
  } catch {
    return null;
  }
}

/** Estado do canal local que o app abre para o `larafim-mcp`. */
export interface McpStatus {
  /** A pessoa ligou o MCP em Configurações. */
  enabled: boolean;
  /** Aplica sem prévia, roda o Artisan e vê as saídas. */
  full_access: boolean;
  /** O canal está aberto agora. */
  listening: boolean;
  /** Chamadas de ferramenta em andamento. */
  active_calls: number;
  /** Tarefas longas pedidas pelo assistente que ainda rodam. */
  running_tasks: number;
  /** Segundos desde 1970 da última chamada. */
  last_call: number | null;
  error: string | null;
}

// No navegador, `?mcp=on` mostra o canal ligado e com atividade.
let mockStatus: McpStatus = {
  enabled: mockMode === "on",
  full_access: false,
  listening: mockMode === "on",
  active_calls: 0,
  running_tasks: mockMode === "on" ? 1 : 0,
  last_call: mockMode === "on" ? Math.floor(Date.now() / 1000) - 42 : null,
  error: null,
};

export const mcpApi = inTauri
  ? {
      info: () => invoke<McpInfo>("mcp_info"),
      openVscode: () => invoke<void>("mcp_open_vscode"),
      status: () => invoke<McpStatus>("mcp_status"),
      setEnabled: (enabled: boolean) => invoke<McpStatus>("mcp_set_enabled", { enabled }),
      setFullAccess: (enabled: boolean) => invoke<McpStatus>("mcp_set_full_access", { enabled }),
    }
  : {
      ...mock,
      status: async () => mockStatus,
      setFullAccess: async (enabled: boolean) => {
        mockStatus = { ...mockStatus, full_access: enabled };
        mockEmit("mcp:status", mockStatus);
        return mockStatus;
      },
      setEnabled: async (enabled: boolean) => {
        mockStatus = { ...mockStatus, enabled, listening: enabled, active_calls: 0 };
        mockEmit("mcp:status", mockStatus);
        return mockStatus;
      },
    };
