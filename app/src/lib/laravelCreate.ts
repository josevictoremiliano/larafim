// Progresso do "Novo projeto Laravel", lido da saída do Composer/npm.
// O comando imprime marcadores (`@@larafim:npm`…) entre as etapas; o resto
// vem das linhas do Composer ("Package operations: 110 installs", "- Installing …").
// A saída é dado de fora: aqui só se procuram textos e números, nada vira HTML.

export type StepId = "download" | "packages" | "configure" | "npm" | "build" | "git" | "pest" | "boost" | "register";
export type StepState = "pending" | "active" | "done" | "failed";

export interface Step {
  id: StepId;
  state: StepState;
}

/** Problema reconhecido na saída, para uma dica em vez do log cru. */
export type Hint = "locked" | "network" | null;

const MARK = "@@larafim:";

/** Peso de cada etapa na barra (proporcional ao tempo típico) e tempo típico (s), para a barra andar nas etapas sem contagem. */
const WEIGHT: Record<StepId, number> = { download: 6, packages: 34, configure: 5, npm: 15, build: 12, git: 2, pest: 14, boost: 8, register: 2 };
const TYPICAL: Record<StepId, number> = { download: 20, packages: 60, configure: 10, npm: 45, build: 25, git: 4, pest: 50, boost: 30, register: 3 };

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

  constructor(withNode: boolean, extras: Extras = { git: false, pest: false, boost: false }, now = Date.now()) {
    // Mesma ordem do Rust (setup_stages): criação, npm, Git, Pest, Boost.
    this.order = [
      "download",
      "packages",
      "configure",
      ...(withNode ? (["npm", "build"] as const) : []),
      ...(extras.git ? (["git"] as const) : []),
      ...(extras.pest ? (["pest"] as const) : []),
      ...(extras.boost ? (["boost"] as const) : []),
      "register",
    ];
    const sum = this.order.reduce((n, s) => n + WEIGHT[s], 0);
    let at = 0;
    for (const s of this.order) {
      this.spans.set(s, [at / sum, (at + WEIGHT[s]) / sum]);
      at += WEIGHT[s];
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
      const secs = (now - this.since) / 1000;
      f = 0.9 * (1 - Math.exp(-secs / TYPICAL[this.current]));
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
