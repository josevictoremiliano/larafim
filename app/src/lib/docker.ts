// Docker Compose do projeto: situação (lida quando a seção abre), subir,
// parar e logs. A saída do Docker é dado de fora: só vira texto.
import { invoke } from "@tauri-apps/api/core";
import { inTauri, mockEmit } from "./api";
import type { DockerConfig } from "./projects";
import type { RunResult } from "./tools";

export interface DockerService {
  name: string;
  /** Portas TCP publicadas no Windows. */
  ports: number[];
  /** Tem build: a primeira subida compila a imagem. */
  build: boolean;
  /** running, exited, restarting… ou vazio (sem contêiner). */
  state: string;
  health: string;
}

export interface DockerInfo {
  installed: boolean;
  running: boolean;
  error: string | null;
  files: string[];
  file: string | null;
  services: DockerService[];
  /** Serviços que os scripts do package.json sobem (dev:infra). */
  suggested: string[];
  conflicts: { service: string; port: number }[];
  config: DockerConfig | null;
  busy: boolean;
  logs: string[];
}

export type DockerAction = "up" | "stop" | "down";

/** Chave dos eventos node:log/node:status do comando do Docker do projeto. */
export const dockerKey = (path: string) => `docker:${path.replaceAll("/", "\\").toLowerCase()}`;

// ---------- Dados de exemplo (navegador) ----------
const mockState = new Map<string, Record<string, string>>();
const mockConfig = new Map<string, DockerConfig | null>();

const mock = {
  info: async (path: string, file?: string | null): Promise<DockerInfo> => {
    await new Promise((r) => setTimeout(r, 400));
    const st = mockState.get(path) ?? {};
    const all: [string, number[], boolean][] = [
      ["api", [3333], true],
      ["livekit", [7880, 7881], false],
      ["redis", [6379], false],
      ["web", [3000], true],
    ];
    return {
      installed: true,
      running: true,
      error: null,
      files: ["docker-compose.yml", "docker-compose.prod.yml"],
      file: file ?? mockConfig.get(path)?.file ?? "docker-compose.yml",
      services: all.map(([name, ports, build]) => ({ name, ports, build, state: st[name] ?? "", health: st[name] === "running" && name === "redis" ? "healthy" : "" })),
      suggested: ["redis", "livekit"],
      conflicts: st.redis === "running" ? [] : [{ service: "redis", port: 6379 }],
      config: mockConfig.get(path) ?? null,
      busy: false,
      logs: [],
    };
  },
  run: async (path: string, action: DockerAction, _file: string, services: string[]) => {
    const key = dockerKey(path);
    const lines =
      action === "up"
        ? services.flatMap((s) => [` Container app-${s}-1  Creating`, ` Container app-${s}-1  Started`]).concat(services.map((s) => ` Container app-${s}-1  Healthy`))
        : services.map((s) => ` Container app-${s}-1  Stopped`);
    lines.forEach((line, i) => setTimeout(() => mockEmit("node:log", { key, line }), 250 * (i + 1)));
    setTimeout(
      () => {
        const st = mockState.get(path) ?? {};
        const names = action === "down" ? Object.keys(st) : services;
        for (const s of names) st[s] = action === "up" ? "running" : action === "stop" ? "exited" : "";
        mockState.set(path, st);
        mockEmit("node:status", { key, state: "exited", port: null, exit_code: 0, command: "" });
        mockEmit("docker:changed", key);
      },
      250 * (lines.length + 1),
    );
  },
  cancel: async (_path: string) => {},
  logs: async (_path: string, _file: string, service: string): Promise<RunResult> => ({
    ok: true,
    output: `${service}-1  | Ready to accept connections tcp\n${service}-1  | listening on :${service === "redis" ? 6379 : 3000}`,
    millis: 300,
  }),
  save: async (path: string, config: DockerConfig | null) => {
    mockConfig.set(path, config);
  },
};

export const dockerApi = inTauri
  ? {
      info: (path: string, file?: string | null) => invoke<DockerInfo>("docker_info", { path, file: file ?? null }),
      run: (path: string, action: DockerAction, file: string, services: string[]) => invoke<void>("docker_run", { path, action, file, services }),
      cancel: (path: string) => invoke<void>("docker_cancel", { path }),
      logs: (path: string, file: string, service: string) => invoke<RunResult>("docker_logs", { path, file, service }),
      save: (path: string, config: DockerConfig | null) => invoke<void>("docker_save", { path, config }),
    }
  : mock;
