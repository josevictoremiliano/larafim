// "Novo projeto Node": catálogo (vem do Rust), criação e progresso.
// O comando imprime marcadores (`@@larafim:install`…) entre as etapas; a
// saída é dado de fora: aqui só se procuram textos, nada vira HTML.
import { invoke } from "@tauri-apps/api/core";
import { inTauri, mockEmit } from "./api";

export type NodeKind = "frontend" | "backend";
export type Manager = "npm" | "pnpm" | "yarn" | "bun";

export interface NodeTemplate {
  id: string;
  label: string;
  kind: NodeKind;
  /** Resumo no cartão ("Vite · SPA"). */
  about: string;
  /** Dá para escolher JavaScript ou TypeScript. */
  language_choice: boolean;
  node_min: number;
}

export interface NodeCreateInfo {
  templates: NodeTemplate[];
  managers: Manager[];
  node_major: number | null;
}

export interface NewNode {
  name: string;
  root: string;
  template: string;
  manager: Manager;
  typescript: boolean;
  git: boolean;
}

export interface NodeCreated {
  key: string;
  path: string;
  ok: boolean;
  cancelled: boolean;
  error: string | null;
  /** Criado, mas o Git falhou. */
  warning: string | null;
}

export type NodeStepId = "scaffold" | "install" | "git" | "register";
export type NodeStepState = "pending" | "active" | "done" | "failed";

const MARK = "@@larafim:";
/** Tempo típico (s) de cada etapa: a barra anda sozinha dentro dela. */
const TYPICAL: Record<NodeStepId, number> = { scaffold: 25, install: 45, git: 3, register: 2 };

/** Etapas de cada modelo, na mesma ordem do Rust (`stages` em node_create.rs). */
export function stepsFor(template: string, git: boolean): NodeStepId[] {
  const own = template === "express" || template === "fastify";
  return [
    ...(own ? [] : (["scaffold"] as const)),
    // O create-hono instala dentro do próprio gerador.
    ...(template === "hono" ? [] : (["install"] as const)),
    ...(git ? (["git"] as const) : []),
    "register",
  ];
}

export class NodeProgress {
  readonly order: NodeStepId[];
  current: NodeStepId;
  failed = false;
  done = false;
  private since: number;

  constructor(order: NodeStepId[], now = Date.now()) {
    this.order = order;
    this.current = order[0];
    this.since = now;
  }

  /** Lê uma linha. Devolve o que mostrar no log (`null` = esconder o marcador). */
  feed(line: string, now = Date.now()): string | null {
    const at = line.indexOf(MARK);
    if (at < 0) return line;
    const step = line.slice(at + MARK.length).trim() as NodeStepId;
    if (this.order.includes(step) && this.order.indexOf(step) > this.order.indexOf(this.current)) {
      this.current = step;
      this.since = now;
    }
    const before = line.slice(0, at).trimEnd();
    return before ? before : null;
  }

  /** Terminou um processo: as etapas de comando acabaram, falta cadastrar. */
  finish(ok: boolean) {
    if (ok) {
      this.current = "register";
      this.done = true;
    } else this.failed = true;
  }

  steps(): { id: NodeStepId; state: NodeStepState }[] {
    const at = this.order.indexOf(this.current);
    return this.order.map((id, i) => ({
      id,
      state: this.done || i < at ? "done" : i === at ? (this.failed ? "failed" : "active") : "pending",
    }));
  }

  value(now = Date.now()): number {
    if (this.done) return 1;
    const sum = this.order.reduce((n, s) => n + TYPICAL[s], 0);
    const at = this.order.indexOf(this.current);
    const before = this.order.slice(0, at).reduce((n, s) => n + TYPICAL[s], 0);
    const inside = Math.min(0.9, (now - this.since) / 1000 / TYPICAL[this.current]);
    return (before + inside * TYPICAL[this.current]) / sum;
  }
}

// ---------- Dados de exemplo (navegador) ----------
const T = (id: string, label: string, kind: NodeKind, about: string, language_choice = true, node_min = 20): NodeTemplate => ({
  id, label, kind, about, language_choice, node_min,
});

const mock = {
  info: async (): Promise<NodeCreateInfo> => ({
    templates: [
      T("vite-react", "React", "frontend", "Vite · SPA"),
      T("vite-vue", "Vue", "frontend", "Vite · SPA"),
      T("vite-svelte", "Svelte", "frontend", "Vite · SPA"),
      T("vite-vanilla", "Vanilla", "frontend", "Vite"),
      T("next", "Next.js", "frontend", "React · App Router · Tailwind"),
      T("sveltekit", "SvelteKit", "frontend", "Svelte · SSR"),
      T("astro", "Astro", "frontend", "Sites · TypeScript", false, 22),
      T("express", "Express", "backend", "API · REST"),
      T("fastify", "Fastify", "backend", "API · REST"),
      T("hono", "Hono", "backend", "API · TypeScript", false),
      T("nestjs", "NestJS", "backend", "API · Controllers"),
    ],
    managers: ["npm", "pnpm"],
    node_major: 22,
  }),
  create: async (input: NewNode) => {
    const key = `node-create:d:\\www\\${input.name}`;
    const steps = stepsFor(input.template, input.git);
    const lines = [
      ...(steps.includes("scaffold") ? ["@@larafim:scaffold", `Scaffolding project in D:\\www\\${input.name}...`, "Done."] : []),
      ...(steps.includes("install") ? ["@@larafim:install", "added 214 packages in 18s"] : []),
      ...(input.git ? ["@@larafim:git"] : []),
    ];
    lines.forEach((line, i) => setTimeout(() => mockEmit("node:log", { key, line }), 500 * (i + 1)));
    const end = 500 * (lines.length + 1);
    setTimeout(
      () => mockEmit("node:created", { key, path: `D:\\www\\${input.name}`, ok: true, cancelled: false, error: null, warning: null }),
      end + 600,
    );
    return key;
  },
  cancel: async (_key: string) => {},
};

export const nodeCreateApi = inTauri
  ? {
      info: () => invoke<NodeCreateInfo>("node_create_info"),
      create: (input: NewNode) => invoke<string>("node_create", { input }),
      cancel: (key: string) => invoke<void>("node_create_cancel", { key }),
    }
  : mock;
