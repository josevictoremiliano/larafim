// Ferramentas: Mailpit, logs, workers do Laravel, Xdebug e projeto Laravel novo.
import { invoke } from "@tauri-apps/api/core";
import { inTauri, mockEmit } from "./api";
import type { DevInfo } from "./node";
import type { DiffLine } from "./services";

export interface MailpitStatus {
  installed: boolean;
  version: string | null;
  running: boolean;
  ui_url: string;
  smtp: string;
}

export interface LogFile {
  name: string;
  size: number;
  modified: number;
}

export interface LogChunk {
  text: string;
  offset: number;
  reset: boolean;
}

export interface XdebugInfo {
  downloaded: boolean;
  enabled: boolean;
  launch_json: string;
}

export type Worker = "queue" | "schedule" | "reverb";
/** Linguagem do projeto novo. */
export type Stack = "php" | "go" | "rust";
export type Kit = "none" | "react" | "vue" | "svelte" | "livewire";

/** Starter kit do "Novo Laravel" (a lista vem do Rust; sempre o Laravel mais novo). */
export interface LaravelKit {
  id: Kit;
  /** "React"; vazio no "só Laravel". */
  label: string;
  package: string;
  /** Tem a variante com times. */
  teams: boolean;
  php_min: string;
  php_max: string;
}

/** "8.3" → 803, para comparar minors. */
export const minorNum = (v: string) => {
  const [a, b] = v.split(".").map(Number);
  return Number.isInteger(a) && Number.isInteger(b) ? a * 100 + b : NaN;
};

export const kitAccepts = (t: LaravelKit, php: string) =>
  minorNum(t.php_min) <= minorNum(php) && minorNum(php) <= minorNum(t.php_max);

export interface ReverbPreview {
  installed: boolean;
  port: number;
  diff: DiffLine[];
  from_example: boolean;
  no_env: boolean;
}

/** Ferramentas das ações rápidas (Node: instalar dependências ou rodar um script). */
export type RunTool = "artisan" | "composer" | "node-install" | "node-script";

/** Scripts do package.json para botões e situação do node_modules. */
export interface NodeQuickInfo {
  manager: "npm" | "pnpm" | "yarn" | "bun";
  scripts: string[];
  deps: "none" | "missing" | "stale" | "ok";
  manager_found: boolean;
}

/** Resultado de uma ação rápida (`php artisan …`, `composer …`). */
export interface RunResult {
  ok: boolean;
  output: string;
  millis: number;
}

export interface NewLaravel {
  name: string;
  root: string;
  stack: Stack;
  /** Só no PHP (`null` em Go e Rust). */
  php: string | null;
  kit: Kit | null;
  teams: boolean;
  /** Etapas extras, como no `laravel new`. */
  git: boolean;
  pest: boolean;
  boost: boolean;
  /** PHP: SQLite ou MariaDB. Go e Rust: PostgreSQL ou configurar depois. */
  database: "sqlite" | "mariadb" | "postgres" | "none";
}

/** O que falta para criar um projeto Go ou Rust. */
export interface Requirement {
  label: string;
  section: "toolchain" | "node" | "services";
  /** `false` = só avisa. */
  required: boolean;
}

export interface Created {
  key: string;
  path: string;
  ok: boolean;
  error: string | null;
  /** Criado, mas uma etapa extra (Git, Pest, Boost) falhou. */
  warning: string | null;
  /** Se falhou: ficou uma pasta incompleta? */
  folder_exists: boolean;
}

export const workerKey = (path: string, w: Worker) => `${path.toLowerCase()}|${w}`;

// ---------- Dados de exemplo (navegador) ----------
let mailRunning = false;
let mockDepsInstalled = false;
let xdebugOn = false;
let mockLog = [
  "[2026-11-20 18:00:01] local.INFO: Pedido 42 criado  ",
  '[2026-11-20 18:00:02] local.DEBUG: Cache da vitrine renovado {"chaves":12}',
  "[2026-11-20 18:00:03] local.WARNING: Imagem do produto 7 não encontrada, usando a padrão  ",
  "[2026-11-20 18:00:04] local.INFO: Pedido 43 criado  ",
  '[2026-11-20 18:00:05] local.ERROR: cURL error 7: Failed to connect to frete.exemplo port 443 {"userId":3,"exception":"[object] (Illuminate\\\\Http\\\\Client\\\\ConnectionException(code: 0): cURL error 7: Failed to connect to frete.exemplo port 443 at C:\\\\Projetos\\\\loja-virtual\\\\vendor\\\\laravel\\\\framework\\\\src\\\\Illuminate\\\\Http\\\\Client\\\\PendingRequest.php:1621)',
  "[stacktrace]",
  "#0 C:\\\\Projetos\\\\loja-virtual\\\\vendor\\\\laravel\\\\framework\\\\src\\\\Illuminate\\\\Support\\\\helpers.php(338): Illuminate\\\\Http\\\\Client\\\\PendingRequest->Illuminate\\\\Http\\\\Client\\\\{closure}()",
  "#1 C:\\\\Projetos\\\\loja-virtual\\\\vendor\\\\laravel\\\\framework\\\\src\\\\Illuminate\\\\Http\\\\Client\\\\PendingRequest.php(927): retry()",
  "#2 C:\\\\Projetos\\\\loja-virtual\\\\vendor\\\\laravel\\\\framework\\\\src\\\\Illuminate\\\\Http\\\\Client\\\\PendingRequest.php(784): Illuminate\\\\Http\\\\Client\\\\PendingRequest->send()",
  "#3 C:\\\\Projetos\\\\loja-virtual\\\\app\\\\Services\\\\Frete.php(21): Illuminate\\\\Http\\\\Client\\\\PendingRequest->get()",
  "#4 C:\\\\Projetos\\\\loja-virtual\\\\app\\\\Http\\\\Controllers\\\\CarrinhoController.php(48): App\\\\Services\\\\Frete->calcular()",
  "#5 C:\\\\Projetos\\\\loja-virtual\\\\vendor\\\\laravel\\\\framework\\\\src\\\\Illuminate\\\\Routing\\\\Controller.php(54): App\\\\Http\\\\Controllers\\\\CarrinhoController->frete()",
  "#6 C:\\\\Projetos\\\\loja-virtual\\\\vendor\\\\laravel\\\\framework\\\\src\\\\Illuminate\\\\Routing\\\\ControllerDispatcher.php(43): Illuminate\\\\Routing\\\\Controller->callAction()",
  "#7 C:\\\\Projetos\\\\loja-virtual\\\\public\\\\index.php(17): Illuminate\\\\Foundation\\\\Application->handleRequest()",
  "#8 {main}",
  '"} ',
  "[2026-11-20 18:00:06] local.INFO: Pedido 44 criado  ",
  "",
].join("\n");

const mock = {
  mailpitStatus: async (): Promise<MailpitStatus> => ({
    installed: true,
    version: "v1.34.0",
    running: mailRunning,
    ui_url: "http://mail.offline",
    smtp: "127.0.0.1:1025",
  }),
  mailpitInstall: async () => {},
  mailpitStart: async () => void ((mailRunning = true), mockEmit("services-changed", null)),
  mailpitStop: async () => void ((mailRunning = false), mockEmit("services-changed", null)),
  openMailpit: async () => void window.open("about:blank"),
  mailPreview: async (_path: string, _kind: string): Promise<DiffLine[]> => [
    { key: "MAIL_MAILER", before: "log", after: "smtp" },
    { key: "MAIL_HOST", before: null, after: "127.0.0.1" },
    { key: "MAIL_PORT", before: null, after: "1025" },
  ],
  mailApply: async (_path: string, _kind: string) => {},
  logFiles: async (_path: string): Promise<LogFile[]> => [{ name: "laravel.log", size: mockLog.length, modified: 1795212000 }],
  logRead: async (_path: string, _name: string, offset: number | null): Promise<LogChunk> =>
    offset === null ? { text: mockLog, offset: mockLog.length, reset: true } : { text: "", offset: offset, reset: false },
  logClear: async (_path: string, _name: string) => void (mockLog = ""),
  logOpen: async (_path: string, _name: string) => {},
  workerSet: async (_path: string, _w: Worker, _enabled: boolean) => {},
  workerRestart: async (_path: string, _w: Worker) => {},
  processInfo: async (key: string): Promise<DevInfo> => ({
    status: { key, state: "running", port: null, exit_code: null, command: "php artisan queue:work" },
    logs: ["INFO  Processing jobs from the [default] queue."],
  }),
  hasReverb: async (_path: string) => true,
  installReverb: async (_path: string) => {},
  queuesDiscover: async (_path: string) => ["default", "whatsapp-inbound", "whatsapp", "chat"],
  queuesSet: async (_path: string, text: string) => text.split(",").map((q) => q.trim()).filter(Boolean),
  reverbPreview: async (_path: string): Promise<ReverbPreview> => ({
    installed: true,
    port: 8081,
    diff: [
      { key: "BROADCAST_CONNECTION", before: "log", after: "reverb" },
      { key: "REVERB_HOST", before: "localhost", after: "127.0.0.1" },
      { key: "REVERB_PORT", before: "8080", after: "8081" },
      { key: "REVERB_SERVER_PORT", before: null, after: "8081" },
    ],
    from_example: false,
    no_env: false,
  }),
  xdebugInfo: async (_v: string): Promise<XdebugInfo> => ({
    downloaded: xdebugOn,
    enabled: xdebugOn,
    launch_json: '{\n  "name": "Larafim: ouvir Xdebug",\n  "type": "php",\n  "request": "launch",\n  "port": 9003\n}',
  }),
  xdebugSet: async (v: string, enabled: boolean) => ((xdebugOn = enabled), mock.xdebugInfo(v)),
  projectRun: async (_path: string, tool: RunTool, command: string): Promise<RunResult> => {
    await new Promise((r) => setTimeout(r, 700));
    if (tool === "node-install") {
      mockDepsInstalled = true;
      return { ok: true, output: "added 214 packages, and audited 215 packages in 9s", millis: 9100 };
    }
    if (tool === "node-script") {
      if (command === "lint") return { ok: false, output: "src/App.tsx\n  4:7  error  'x' is assigned a value but never used  no-unused-vars\n\n✖ 1 problem (1 error, 0 warnings)", millis: 2300 };
      return { ok: true, output: `> ${command}\n\n✓ ${command} ok`, millis: 3400 };
    }
    if (command.startsWith("serve")) throw "o serve fica rodando: use o terminal do projeto ou os workers";
    const out: Record<string, string> = {
      migrate: "INFO  Running migrations.\n\n  2026_11_23_000000_create_posts_table .... 12.4ms DONE",
      "migrate --seed": "INFO  Nothing to migrate.\n\nINFO  Seeding database.",
      "cache:clear": "INFO  Application cache cleared successfully.",
      "optimize:clear": "INFO  Clearing cached bootstrap files.\n\n  config ......... 2.1ms DONE\n  cache .......... 4.0ms DONE\n  routes ......... 0.9ms DONE",
    };
    return { ok: true, output: out[command] ?? `${tool} ${command}: ok`, millis: 700 };
  },
  laravelKits: async (): Promise<LaravelKit[]> => {
    const kit = (id: Kit, label: string) => ({
      id, label, package: id === "none" ? "laravel/laravel" : `laravel/${id}-starter-kit:dev-main`, teams: id !== "none", php_min: "8.3", php_max: "8.5",
    });
    return [kit("none", ""), kit("react", "React"), kit("vue", "Vue"), kit("svelte", "Svelte"), kit("livewire", "Livewire")];
  },
  laravelMissing: async (stack: Stack, database: string): Promise<Requirement[]> =>
    stack === "php" ? [] : database === "postgres" && stack === "rust" ? [{ label: "Laravel CLI", section: "toolchain", required: true }, { label: "PostgreSQL", section: "services", required: true }] : [],
  laravelCreate: async (input: NewLaravel) => {
    // Simula a saída real (Composer + npm) para ver o progresso no navegador.
    const key = `create:d:\\www\\${input.name}`;
    const pkgs = ["laravel/framework", "symfony/console", "symfony/mime", "nesbot/carbon", "guzzlehttp/guzzle", "laravel/tinker", "pestphp/pest"];
    const compiled = ["Starter app downloaded  5.18s", "npm dependencies installed  8.26s", "Application compiled  3.88s", "Application ready", ...(input.git ? ["@@larafim:git"] : [])];
    const lines = input.stack !== "php" ? compiled : [
      "@@larafim:composer",
      `Creating a "laravel/laravel" project at "./${input.name}"`,
      "Installing laravel/laravel (v13.11.0)",
      "Loading composer repositories with package information",
      "Updating dependencies",
      `Package operations: ${pkgs.length} installs, 0 updates, 0 removals`,
      ...pkgs.map((p) => `  - Downloading ${p}`),
      ...pkgs.map((p) => `  - Installing ${p}: Extracting archive`),
      "Generating optimized autoload files",
      "> @php artisan key:generate --ansi",
      "   INFO  Application key set successfully.",
      "> @php artisan migrate --graceful --ansi",
      "   INFO  Running migrations.",
      ...(input.kit === "none" ? [] : ["@@larafim:npm", "added 263 packages in 21s", "@@larafim:build", "vite v7.1.0 building for production...", "✓ 1712 modules transformed.", "✓ built in 6.12s"]),
      ...(input.git ? ["@@larafim:git"] : []),
      ...(input.pest ? ["@@larafim:pest", "Package operations: 31 installs, 0 updates, 1 removal", "  - Installing pestphp/pest (v4.3.0): Extracting archive", "  INFO  Converting tests to Pest.", "  ✓ 12 files converted"] : []),
      ...(input.boost ? ["@@larafim:boost", "  - Installing laravel/boost (v2.10.4): Extracting archive", "  Boost installed: guidelines and MCP configured."] : []),
    ];
    lines.forEach((line, i) => setTimeout(() => mockEmit("node:log", { key, line }), 350 * (i + 1)));
    const end = 350 * (lines.length + 1);
    setTimeout(() => mockEmit("node:status", { key, state: "exited", port: null, exit_code: 0, command: "" }), end);
    setTimeout(() => mockEmit("laravel:created", { key, path: `D:\\www\\${input.name}`, ok: true, error: null, warning: null, folder_exists: true }), end + 800);
    return key;
  },
  laravelCancel: async (_key: string) => {},
  nodeQuickInfo: async (path: string): Promise<NodeQuickInfo> => ({
    manager: path.endsWith("site-institucional") ? "pnpm" : "npm",
    scripts: ["build", "test", "lint", "typecheck", "format", "db:seed"],
    deps: mockDepsInstalled ? "ok" : path.endsWith("site-institucional") ? "missing" : "stale",
    manager_found: true,
  }),
};

export const toolsApi = inTauri
  ? {
      mailpitStatus: () => invoke<MailpitStatus>("mailpit_status"),
      mailpitInstall: () => invoke<void>("mailpit_install"),
      mailpitStart: () => invoke<void>("mailpit_start"),
      mailpitStop: () => invoke<void>("mailpit_stop"),
      openMailpit: () => invoke<void>("open_mailpit"),
      mailPreview: (path: string, kind: string) => invoke<DiffLine[]>("project_mail_preview", { path, kind }),
      mailApply: (path: string, kind: string) => invoke<void>("project_mail_apply", { path, kind }),
      logFiles: (path: string) => invoke<LogFile[]>("log_files", { path }),
      logRead: (path: string, name: string, offset: number | null) => invoke<LogChunk>("log_read", { path, name, offset }),
      logClear: (path: string, name: string) => invoke<void>("log_clear", { path, name }),
      logOpen: (path: string, name: string) => invoke<void>("log_open", { path, name }),
      workerSet: (path: string, worker: Worker, enabled: boolean) => invoke<void>("worker_set", { path, worker, enabled }),
      workerRestart: (path: string, worker: Worker) => invoke<void>("worker_restart", { path, worker }),
      processInfo: (key: string) => invoke<DevInfo>("process_info", { key }),
      hasReverb: (path: string) => invoke<boolean>("has_reverb", { path }),
      installReverb: (path: string) => invoke<void>("project_install_reverb", { path }),
      reverbPreview: (path: string) => invoke<ReverbPreview>("reverb_preview", { path }),
      queuesDiscover: (path: string) => invoke<string[]>("queues_discover", { path }),
      queuesSet: (path: string, text: string) => invoke<string[]>("queues_set", { path, text }),
      xdebugInfo: (version: string) => invoke<XdebugInfo>("xdebug_info", { version }),
      xdebugSet: (version: string, enabled: boolean) => invoke<XdebugInfo>("xdebug_set", { version, enabled }),
      projectRun: (path: string, tool: RunTool, command: string) =>
        invoke<RunResult>("project_run", { path, tool, command }),
      laravelKits: () => invoke<LaravelKit[]>("laravel_kits"),
      laravelMissing: (stack: Stack, database: string) => invoke<Requirement[]>("laravel_missing", { stack, database }),
      laravelCreate: (input: NewLaravel) => invoke<string>("laravel_create", { input }),
      laravelCancel: (key: string) => invoke<void>("laravel_cancel", { key }),
      nodeQuickInfo: (path: string) => invoke<NodeQuickInfo>("node_quick_info", { path }),
    }
  : mock;
