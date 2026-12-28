// Progresso do "Novo projeto Laravel", lido da saída do Composer/npm.
// O comando imprime marcadores (`@@larafim:npm`…) entre as etapas; o resto
// vem das linhas do Composer ("Package operations: 110 installs", "- Installing …").
// Em Go e Rust quem cria é a CLI do Laravel, que avisa quando cada etapa termina.
// A saída é dado de fora: aqui só se procuram textos e números, nada vira HTML.

import type { Stack } from "./tools";

export type StepId = "download" | "packages" | "configure" | "npm" | "build" | "compile" | "git" | "pest" | "boost" | "register";
export type StepState = "pending" | "active" | "done" | "failed";

export interface Step {
  id: StepId;
  state: StepState;
}

/** Problema reconhecido na saída, para uma dica em vez do log cru. */
export type Hint = "locked" | "network" | null;

const MARK = "@@larafim:";

/** Peso de cada etapa na barra (proporcional ao tempo típico) e tempo típico (s), para a barra andar nas etapas sem contagem. */
const WEIGHT: Record<StepId, number> = { download: 6, packages: 34, configure: 5, npm: 15, build: 12, compile: 10, git: 2, pest: 14, boost: 8, register: 2 };
const TYPICAL: Record<StepId, number> = { download: 20, packages: 60, configure: 10, npm: 45, build: 25, compile: 10, git: 4, pest: 50, boost: 30, register: 3 };

/** O Rust compila todas as dependências na primeira vez: domina o tempo. */
const RUST_COMPILE = { weight: 90, typical: 90 };

/** Fim de cada etapa da CLI do Laravel → a que começa em seguida. */
const CLI_DONE: [RegExp, StepId][] = [
  [/^Starter app downloaded\b/, "npm"],
  [/^npm dependencies installed\b/, "compile"],
];

/** Etapas que o usuário escolheu além da criação. */
export interface Extras {
  git: boolean;
  pest: boolean;
  boost: boolean;
}

export class CreateProgress {
  readonly order: StepId[];
  current: StepId = "download";
  failed = false;
  done = false;
  retried = false;
  hint: Hint = null;
  /** Pacote sendo instalado agora ("laravel/framework"). */
  detail = "";
  /** Pacotes do Composer: total anunciado e quantos já foram instalados. */
  total = 0;
  private downloads = 0;
  private installs = 0;
  private since = 0;

  /** Quantos já passaram: os instalados ou, antes disso, os baixados. */
  get installed() {
    return Math.min(this.total, this.installs || this.downloads);
  }

  /** Faixa (0–1) de cada etapa na barra. */
  private spans = new Map<StepId, [number, number]>();

  constructor(
    withNode: boolean,
    extras: Extras = { git: false, pest: false, boost: false },
    private stack: Stack = "php",
    now = Date.now(),
  ) {
    // Mesma ordem do Rust (setup_stages): criação, npm, Git, Pest, Boost.
    this.order = [
      "download",
      ...(stack === "php" ? (["packages", "configure"] as const) : (["npm", "compile"] as const)),
      ...(stack === "php" && withNode ? (["npm", "build"] as const) : []),
      ...(extras.git ? (["git"] as const) : []),
      ...(extras.pest ? (["pest"] as const) : []),
      ...(extras.boost ? (["boost"] as const) : []),
      "register",
    ];
    const weight = (s: StepId) => (s === "compile" && stack === "rust" ? RUST_COMPILE.weight : WEIGHT[s]);
    const sum = this.order.reduce((n, s) => n + weight(s), 0);
    let at = 0;
    for (const s of this.order) {
      this.spans.set(s, [at / sum, (at + weight(s)) / sum]);
      at += weight(s);
    }
    this.since = now;
  }

  private go(step: StepId, now: number) {
    if (this.order.indexOf(step) < this.order.indexOf(this.current) && !this.retried) return;
    if (step !== this.current) this.since = now;
    this.current = step;
    this.detail = "";
  }

  /** Lê uma linha. Devolve o que deve aparecer no log (`null` = nada). */
  feed(raw: string, now = Date.now()): string | null {
    // Um comando que termina sem quebra de linha (o Pint, às vezes) cola a
    // saída dele no marcador seguinte: o marcador pode vir no meio da linha.
    const at = raw.indexOf(MARK);
    if (at >= 0) {
      const what = raw.slice(at + MARK.length).trim();
      const before = raw.slice(0, at);
      if (what === "retry") {
        this.retried = true;
        this.hint = null;
        this.total = this.downloads = this.installs = 0;
      } else if (what === "composer") this.go("download", now);
      else if (what === "npm") this.go("npm", now);
      else if (what === "build") this.go("build", now);
      else if (what === "git" || what === "pest" || what === "boost") this.go(what, now);
      return before.trim() ? before : null;
    }
    const line = raw.trim();
    if (/permission denied|access is denied|acesso negado|\bEPERM\b|\bEBUSY\b/i.test(line)) this.hint = "locked";
    else if (!this.hint && /could not resolve host|curl error 6|ENOTFOUND|getaddrinfo|connection timed out/i.test(line)) this.hint = "network";

    if (this.stack !== "php") {
      const next = CLI_DONE.find(([re]) => re.test(line));
      if (next) this.go(next[1], now);
      return raw;
    }

    // Pest e Boost também rodam o Composer: só a criação conta pacotes.
    const ops = /^Package operations:\s*(\d+)\s+install/i.exec(line);
    if (ops && (this.current === "download" || this.current === "packages")) {
      this.go("packages", now);
      this.total = Number(ops[1]);
      this.downloads = this.installs = 0;
      return raw;
    }
    if (this.current === "download" || this.current === "packages") {
      // Antes do "Package operations" vêm as do próprio esqueleto: não contam.
      const pkg = /^- (Downloading|Installing) ([\w.-]+\/[\w.-]+)/.exec(line);
      if (pkg && this.current === "packages") {
        if (pkg[1] === "Installing") this.installs++;
        else this.downloads++;
        this.detail = pkg[2];
      }
      if (/^Generating (optimized )?autoload files/i.test(line)) this.go("configure", now);
    }
    if (this.current === "configure") {
      if (/key:generate/.test(line)) this.detail = "key";
      else if (/\bmigrate\b/.test(line)) this.detail = "database";
    }
    return raw;
  }

  /** Um processo terminou bem. Só o último antes do cadastro leva a "Adicionar ao Larafim":
   *  entre os outros, quem anda é o marcador do próximo. */
  exited(now = Date.now()) {
    const reg = this.order.indexOf("register");
    if (this.order.indexOf(this.current) === reg - 1) this.go("register", now);
  }

  finish(ok: boolean) {
    if (ok) this.done = true;
    else this.failed = true;
  }

  /** 0–1. Nas etapas sem contagem a barra anda devagar até perto do fim da etapa. */
  value(now = Date.now()): number {
    if (this.done) return 1;
    const [a, b] = this.spans.get(this.current) ?? [0, 1];
    let f: number;
    if (this.current === "packages" && this.total > 0) {
      // Baixar vale 30% e instalar 70%. Com o cache do Composer não sai
      // "Downloading": a conta vai direto pelos instalados.
      f = this.installs > 0 ? 0.3 + 0.7 * (this.installs / this.total) : 0.3 * (this.downloads / this.total);
      f = Math.min(1, f);
    } else {
      // O relógio da janela anda a cada 250 ms e pode estar atrás do início da etapa.
      const secs = Math.max(0, now - this.since) / 1000;
      f = 0.9 * (1 - Math.exp(-secs / (this.current === "compile" && this.stack === "rust" ? RUST_COMPILE.typical : TYPICAL[this.current])));
    }
    return a + (b - a) * f;
  }

  steps(): Step[] {
    const at = this.order.indexOf(this.current);
    return this.order.map((id, i) => ({
      id,
      state: this.done || i < at ? "done" : i === at ? (this.failed ? "failed" : "active") : "pending",
    }));
  }
}
