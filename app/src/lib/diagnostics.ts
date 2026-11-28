// Ponte de Configurações › Diagnóstico: logs do próprio Larafim e relatório.
import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./api";

export interface LogFile {
  name: string;
  size: number;
}

export interface Diagnostics {
  logs_dir: string;
  files: LogFile[];
  debug_log: boolean;
  /** LARAFIM_LOG definida: ela manda no nível dos logs. */
  env_override: boolean;
}

const mock = {
  info: async (): Promise<Diagnostics> => ({
    logs_dir: "C:\\Users\\voce\\AppData\\Local\\Larafim\\logs",
    files: [
      { name: "larafim.2026-11-28.log", size: 48_213 },
      { name: "larafim.2026-11-27.log", size: 12_904 },
      { name: "larafim.2026-11-26.log", size: 3_310 },
    ],
    debug_log: false,
    env_override: false,
  }),
  openFolder: async () => {},
  openLatest: async () => {},
  report: async () =>
    [
      "Larafim: 0.1.5 (dev)",
      "Windows: Windows 11 24H2 (build 26100)",
      "Idioma: pt-BR",
      "Rede: .offline · HTTP 80 · HTTPS off",
      "PHP: 8.5.13, 8.3.37",
      "Node.js: 24.11.1",
      "MariaDB: 12.3.4",
      "PostgreSQL: -",
      "Projetos: 6",
      "Depuração: off",
      "",
      "--- últimas 200 linhas do log ---",
      "2026-11-28T20:27:27Z  INFO larafim_app_lib: Larafim iniciando version=\"0.1.5\" root=%USERPROFILE%\\AppData\\Local\\Larafim",
      "2026-11-28T20:30:46Z  INFO larafim_app_lib::tools: criando projeto Laravel name=\"loja\" kit=\"none\"",
    ].join("\n"),
};

export const diagnosticsApi = inTauri
  ? {
      info: () => invoke<Diagnostics>("diagnostics"),
      openFolder: () => invoke<void>("open_logs_folder"),
      openLatest: () => invoke<void>("open_latest_log"),
      report: () => invoke<string>("diagnostics_report"),
    }
  : mock;
