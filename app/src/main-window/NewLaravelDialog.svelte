<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import { api, onEvent } from "../lib/api";
  import { pickFolder } from "../lib/folders";
  import Glyph, { type GlyphName } from "../lib/Glyph.svelte";
  import ProgressBar from "../lib/ProgressBar.svelte";
  import Toggle from "../lib/Toggle.svelte";
  import { CreateProgress, type StepId } from "../lib/laravelCreate";
  import type { DevLog, DevStatus } from "../lib/node";
  import { php } from "../lib/php";
  import { app } from "../lib/state.svelte";
  import { kitAccepts, minorNum, toolsApi, type Created, type Kit, type LaravelKit, type NewLaravel, type Requirement, type Stack } from "../lib/tools";

  // Assistente: criar um projeto Laravel novo (sempre a versão mais nova) já
  // cadastrado no Larafim. Durante a criação mostra etapas e porcentagem; o
  // log fica recolhido em "Detalhes".
  let { onclose, ondone }: { onclose: () => void; ondone: (path: string) => void } = $props();

  let name = $state("");
  // svelte-ignore state_referenced_locally
  let root = $state(app.config?.roots[0] ?? "");
  let stack = $state<Stack>("php");
  let phpMinor = $state("");
  let kitId = $state<Kit>("none");
  let teams = $state(false);
  let phpDatabase = $state<"sqlite" | "mariadb">("sqlite");
  // Go e Rust: os projetos novos só trazem o driver do PostgreSQL.
  let compiledDatabase = $state<"postgres" | "none">("postgres");
  const isPhp = $derived(stack === "php");
  const database = $derived<NewLaravel["database"]>(isPhp ? phpDatabase : compiledDatabase);
  // Padrões do `laravel new`: Pest e Boost ligados, Git desligado.
  let testing = $state<"pest" | "phpunit">("pest");
  let boost = $state(true);
  let git = $state(false);
  // Como no Herd: nome e kit à vista; o resto num expansor, com um resumo.
  let optionsOpen = $state(false);

  // Lembra as escolhas da última vez (só conveniência; sem isso, os padrões).
  const PREFS = "larafim:new-laravel";
  try {
    const p = JSON.parse(localStorage.getItem(PREFS) ?? "{}");
    if (["php", "go", "rust"].includes(p.stack)) stack = p.stack;
    if (["none", "react", "vue", "svelte", "livewire"].includes(p.kit)) kitId = p.kit;
    if (p.testing === "pest" || p.testing === "phpunit") testing = p.testing;
    if (typeof p.boost === "boolean") boost = p.boost;
    if (typeof p.git === "boolean") git = p.git;
  } catch {
    /* sem armazenamento: fica com os padrões */
  }
  function savePrefs() {
    try {
      localStorage.setItem(PREFS, JSON.stringify({ stack, kit: kitId, testing, boost, git }));
    } catch {
      /* idem */
    }
  }
  let minors = $state<string[]>([]);
  let kits = $state<LaravelKit[]>([]);
  let loaded = $state(false);
  let missing = $state<Requirement[] | null>(null);

  const stacks: { id: Stack; label: string }[] = [
    { id: "php", label: "PHP" },
    { id: "go", label: "Go" },
    { id: "rust", label: "Rust" },
  ];

  // Confere de novo quando a janela volta ao foco: a pessoa instala o que falta em Configurações.
  let checks = 0;
  async function check() {
    const mine = ++checks;
    const list = await toolsApi.laravelMissing(stack, database).catch(() => null);
    if (mine === checks) missing = list;
  }
  $effect(() => {
    void stack;
    void database;
    missing = null;
    check();
  });
  /** Uma linha por seção das Configurações: "Go, Laravel CLI". */
  const missingBySection = $derived(
    [...new Set((missing ?? []).filter((m) => m.required).map((m) => m.section))].map((section) => ({
      section,
      names: (missing ?? []).filter((m) => m.required && m.section === section).map((m) => m.label).join(", "),
    })),
  );

  const kit = $derived(kits.find((k) => k.id === kitId) ?? null);
  const phpMin = $derived(kits.length ? kits.map((k) => k.php_min).sort((a, b) => minorNum(a) - minorNum(b))[0] : "");

  const about: Record<Kit, string> = {
    none: "Blade · Tailwind",
    react: "Inertia · React · TypeScript",
    vue: "Inertia · Vue · TypeScript",
    svelte: "Inertia · Svelte · TypeScript",
    livewire: "Livewire · Flux",
  };
  const icons: Record<Kit, GlyphName> = { none: "code", react: "layers", vue: "layers", svelte: "layers", livewire: "flash" };
  const kitName = (k: LaravelKit) => (k.id === "none" ? t("Só o Laravel") : k.label);

  let key = $state<string | null>(null);
  let output = $state<string[]>([]);
  let result = $state<Created | null>(null);
  let error = $state<string | null>(null);
  let progress = $state<CreateProgress | null>(null);
  // CreateProgress é uma classe comum: `tick` avisa o Svelte que ela mudou.
  let tick = $state(0);
  let now = $state(Date.now());
  let details = $state(false);
  let box = $state<HTMLPreElement>();
  let nameInput = $state<HTMLInputElement>();

  // O nome é o primeiro campo: já abre com o cursor nele.
  $effect(() => {
    nameInput?.focus();
  });

  $effect(() => {
    Promise.all([php.overview(), toolsApi.laravelKits()]).then(([o, list]) => {
      kits = list;
      // Só os PHPs que algum kit aceita; o mais novo vem selecionado.
      minors = o.rows.filter((r) => r.installed && list.some((k) => kitAccepts(k, r.minor))).map((r) => r.minor);
      minors.sort((a, b) => minorNum(b) - minorNum(a));
      phpMinor = minors[0] ?? "";
      loaded = true;
    });
    // A nova tentativa e as etapas extras rodam com outras chaves (`{key}#…`, ver tools.rs).
    const mine = (k: string) => key !== null && (k === key || k.startsWith(`${key}#`));
    const stops = [
      onEvent("toolchain:done", check),
      onEvent("services-changed", check),
      onEvent<DevLog>("node:log", (l) => {
        if (!mine(l.key) || !progress) return;
        const shown = progress.feed(l.line);
        if (shown !== null) output = [...output.slice(-799), shown];
        tick++;
      }),
      onEvent<DevStatus>("node:status", (s) => {
        // Falha não encerra aqui: o Larafim pode tentar de novo. Quem decide é "laravel:created".
        if (mine(s.key) && s.state === "exited" && s.exit_code === 0 && progress) {
          progress.exited();
          tick++;
        }
      }),
      onEvent<Created>("laravel:created", (c) => {
        if (c.key !== key) return;
        result = c;
        progress?.finish(c.ok);
        if (!c.ok) {
          error = c.error;
          details = true;
        } else if (c.warning) details = true;
        tick++;
      }),
    ];
    return () => stops.forEach((s) => s());
  });

  // A barra anda nas etapas sem contagem (npm, build): relógio só enquanto cria.
  $effect(() => {
    if (!running) return;
    const id = setInterval(() => (now = Date.now()), 250);
    return () => clearInterval(id);
  });

  $effect(() => {
    void output.length;
    void details;
    if (box) box.scrollTop = box.scrollHeight;
  });

  const slug = $derived(name.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, ""));
  const running = $derived(key !== null && result === null && !error);
  const ready = $derived(!!slug && !!root && (isPhp ? !!phpMinor && !!kit : missing !== null && !missing.some((m) => m.required)));

  /** "PHP 8.5 · SQLite · Pest · Boost · Git", ao lado do botão Opções. */
  const summary = $derived(
    (isPhp
      ? [
          phpMinor && `PHP ${phpMinor}`,
          database === "sqlite" ? "SQLite" : "MariaDB",
          kit?.teams && teams && t("Times"),
          testing === "pest" ? "Pest" : "PHPUnit",
          boost && "Boost",
          git && "Git",
        ]
      : [database === "postgres" ? "PostgreSQL" : t("Sem banco"), git && "Git"]
    )
      .filter(Boolean)
      .join(" · "),
  );

  const view = $derived.by(() => {
    void tick;
    if (!progress) return null;
    return { value: progress.value(now), steps: progress.steps(), current: progress.current, p: progress };
  });

  const stepNames: Record<StepId, string> = $derived({
    download: t("Baixar o Laravel"),
    packages: t("Instalar os pacotes do PHP"),
    configure: t("Configurar o projeto"),
    npm: t("Instalar os pacotes do front-end"),
    build: t("Compilar o front-end"),
    compile: t("Compilar o projeto"),
    git: t("Criar o repositório Git"),
    pest: t("Instalar o Pest"),
    boost: t("Instalar o Laravel Boost"),
    register: t("Adicionar ao Larafim"),
  });

  /** Texto miúdo da etapa atual ("42 de 110 · laravel/framework"). */
  const stepDetail = $derived.by(() => {
    if (!view) return "";
    const p = view.p;
    if (view.current === "packages" && p.total) return t("{n} de {total}", { n: p.installed, total: p.total }) + (p.detail ? ` · ${p.detail}` : "");
    if (view.current === "configure" && p.detail === "key") return t("Gerando a chave do app");
    if (view.current === "configure" && p.detail === "database") return t("Preparando o banco de dados");
    if (view.current === "compile" && stack === "rust") return t("na primeira vez, leva alguns minutos");
    if (view.current === "register" && database === "postgres") return t("Preparando o banco de dados");
    if (view.current === "register" && database === "mariadb") return t("Criando o banco no MariaDB");
    return "";
  });

  async function create() {
    if (!ready) return;
    error = null;
    result = null;
    output = [];
    details = false;
    const extras = { git, pest: isPhp && testing === "pest", boost: isPhp && boost };
    progress = new CreateProgress(isPhp && kitId !== "none", extras, stack);
    tick++;
    savePrefs();
    try {
      key = await toolsApi.laravelCreate({
        name: slug, root, stack, php: isPhp ? phpMinor : null, kit: isPhp ? kitId : null, teams: isPhp && !!kit?.teams && teams, database, ...extras,
      });
    } catch (e) {
      error = String(e);
      key = null;
      progress = null;
    }
  }

  async function cancel() {
    if (key) await toolsApi.laravelCancel(key).catch(() => {});
  }

  async function chooseRoot() {
    const dir = await pickFolder(t("Onde criar o projeto"));
    if (dir) root = dir;
  }

  function pickKit(id: Kit) {
    kitId = id;
  }

  // Setas nos grupos de cartões, como um grupo de botões de opção do Windows.
  function arrows<T extends string>(e: KeyboardEvent, ids: T[], current: T, pick: (id: T) => void) {
    const dir = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!dir || !ids.length) return;
    e.preventDefault();
    const id = ids[(ids.indexOf(current) + dir + ids.length) % ids.length];
    pick(id);
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-id="${id}"]`)?.focus();
  }
</script>

<svelte:window onfocus={() => key === null && check()} onkeydown={(e) => e.key === "Escape" && !running && onclose()} />

<div class="smoke" role="presentation" onclick={(e) => e.target === e.currentTarget && !running && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="nl-title">
    {#if key === null}
      <div class="content">
        <div>
          <h2 id="nl-title">{t("Novo projeto Laravel")}</h2>
          <p class="caption">{t("Sempre com a versão mais nova do Laravel.")}</p>
        </div>

        <input class="input name" bind:this={nameInput} bind:value={name} placeholder={t("Nome do projeto")} aria-label={t("Nome")}
          onkeydown={(e) => e.key === "Enter" && ready && create()} />
        <p class="caption address">
          {#if slug && app.config}{t("Endereço:")} <span class="mono">http://{slug}.{app.config.tld}</span>{:else}&nbsp;{/if}
        </p>

        <div class="stacks" role="radiogroup" aria-label={t("Linguagem")} tabindex="-1" onkeydown={(e) => arrows(e, stacks.map((s) => s.id), stack, (id) => (stack = id))}>
          {#each stacks as s (s.id)}
            <button class="stack-btn" class:on={s.id === stack} role="radio" aria-checked={s.id === stack} tabindex={s.id === stack ? 0 : -1} data-id={s.id} onclick={() => (stack = s.id)}>
              {s.label}
            </button>
          {/each}
        </div>

        {#if isPhp}
        <div class="kits" role="radiogroup" aria-label={t("Starter kit")} tabindex="-1" onkeydown={(e) => arrows(e, kits.map((k) => k.id), kitId, pickKit)}>
          {#each kits as k (k.id)}
            <button
              class="kit"
              class:on={k.id === kitId}
              role="radio"
              aria-checked={k.id === kitId}
              tabindex={k.id === kitId ? 0 : -1}
              data-id={k.id}
              onclick={() => pickKit(k.id)}
            >
              <Glyph name={icons[k.id]} size={18} />
              <span class="kit-name">{kitName(k)}</span>
              <span class="kit-about">{about[k.id]}</span>
            </button>
          {/each}
        </div>
        {:else}
          <p class="caption">
            {stack === "go" ? t("Laravel para Go, em beta, com Inertia e React.") : t("Laravel para Rust, em beta, com Inertia e React.")}
            {#if stack === "rust"}{t("A primeira compilação leva alguns minutos, e o projeto ocupa cerca de 2 GB.")}{/if}
          </p>
        {/if}

        <div class="opts">
          <button class="btn subtle exp-head" aria-expanded={optionsOpen} onclick={() => (optionsOpen = !optionsOpen)}>
            <Glyph name={optionsOpen ? "chevronDown" : "chevronRight"} size={12} />
            {t("Opções")}
          </button>
          {#if !optionsOpen}<span class="caption summary" title={root}>{summary}</span>{/if}
        </div>

        {#if optionsOpen}
        {#if isPhp}
        <div class="section-title">{t("Starter kit")}</div>
        <div class="group">
          {#if kit?.teams}
            <div class="row">
              <span class="label stack">
                <span><Glyph name="apps" />{t("Times")}</span>
                <span class="caption">{t("Usuários em equipes, com convites e papéis.")}</span>
              </span>
              <Toggle checked={teams} label={t("Times")} onchange={(v) => (teams = v)} />
            </div>
          {/if}
          <div class="row">
            <span class="label"><Glyph name="bug" />{t("Testes")}</span>
            <div class="select">
              <select bind:value={testing}>
                <option value="pest">Pest</option>
                <option value="phpunit">PHPUnit</option>
              </select>
            </div>
          </div>
          <div class="row">
            <span class="label stack">
              <span><Glyph name="flash" />Laravel Boost</span>
              <span class="caption">{t("Diretrizes e MCP para assistentes de IA (Claude, Cursor, Copilot…).")}</span>
            </span>
            <Toggle checked={boost} label="Laravel Boost" onchange={(v) => (boost = v)} />
          </div>
        </div>
        {/if}

        <div class="section-title">{t("Projeto")}</div>
        <div class="group">
          <div class="row">
            <span class="label"><Glyph name="folder" />{t("Pasta")}</span>
            <span class="pair">
              <span class="caption dir" title={root}>{root || t("Escolha…")}</span>
              <button class="btn" onclick={chooseRoot}>{t("Escolher…")}</button>
            </span>
          </div>
          {#if isPhp}
          <div class="row">
            <span class="label"><Glyph name="code" />{t("Versão do PHP")}</span>
            <div class="select">
              <select bind:value={phpMinor} disabled={!minors.length}>
                {#each minors as m (m)}<option value={m}>PHP {m}</option>{/each}
              </select>
            </div>
          </div>
          {/if}
          <div class="row">
            <span class="label"><Glyph name="database" />{t("Banco de dados")}</span>
            <div class="select">
              {#if isPhp}
                <select bind:value={phpDatabase}>
                  <option value="sqlite">{t("SQLite (padrão do Laravel)")}</option>
                  <option value="mariadb">{t("MariaDB compartilhado")}</option>
                </select>
              {:else}
                <select bind:value={compiledDatabase}>
                  <option value="postgres">{t("PostgreSQL (padrão do Laravel)")}</option>
                  <option value="none">{t("Configurar depois")}</option>
                </select>
              {/if}
            </div>
          </div>
          <div class="row">
            <span class="label stack">
              <span><Glyph name="logs" />{t("Repositório Git")}</span>
              <span class="caption">{isPhp ? t("git init e um commit para cada etapa.") : t("git init e um commit inicial.")}</span>
            </span>
            <Toggle checked={git} label={t("Repositório Git")} onchange={(v) => (git = v)} />
          </div>
        </div>
        {/if}

        {#if !isPhp}
          {#each missingBySection as m (m.section)}
            <div class="infobar need">
              <Glyph name="info" />
              <span class="caption">
                {t("Falta instalar: {names}.", { names: m.names })}
                {#if m.names.includes("Rust")}{t("Depois de instalar o Rust, abra o Larafim de novo.")}{/if}
                {#if m.section === "services"}{t("Ou escolha “Configurar depois” em Opções.")}{/if}
              </span>
              <button class="btn" onclick={() => api.openSettings(m.section)}>{t("Abrir Configurações")}</button>
            </div>
          {/each}
          {#if missing?.some((m) => !m.required)}
            <div class="infobar need">
              <Glyph name="info" />
              <span class="caption">{t("Não encontrei as ferramentas C++ da Microsoft. Sem elas, o Rust não compila.")}</span>
              <button class="btn" onclick={() => api.openSettings("toolchain")}>{t("Abrir Configurações")}</button>
            </div>
          {/if}
        {:else if loaded && !minors.length}
          <p class="caption warn">{t("O Laravel mais novo precisa do PHP {v} ou mais novo. Instale em Configurações › PHP.", { v: phpMin })}</p>
        {:else if kit && kit.id !== "none"}
          <p class="caption">{t("Inclui npm install e build (precisa do Node.js do Larafim).")}</p>
        {/if}
        {#if error}<p class="caption err">{error}</p>{/if}
      </div>
      <div class="footer">
        <button class="btn accent" disabled={!ready} onclick={create}>{t("Criar")}</button>
        <button class="btn" onclick={onclose}>{t("Cancelar")}</button>
      </div>
    {:else if view}
      <div class="content">
        <div>
          <h2 id="nl-title">
            {#if result?.ok}{t("Projeto criado")}{:else if error}{t("Não deu certo")}{:else}{t("Criando {name}", { name: slug })}{/if}
          </h2>
          <p class="caption">
            {#if result?.ok}
              {t("Pronto! O projeto {name} já está na lista.", { name: slug })}
            {:else if error}
              {error}
            {:else}
              {stepNames[view.current]}{stepDetail ? ` · ${stepDetail}` : ""}
            {/if}
          </p>
        </div>

        <div class="meter">
          <ProgressBar value={view.value} />
          <span class="pct">{Math.floor(view.value * 100)}%</span>
        </div>

        <ol class="steps">
          {#each view.steps as s (s.id)}
            <li class={s.state}>
              <span class="mark">
                {#if s.state === "done"}<Glyph name="check" size={12} />
                {:else if s.state === "active"}<span class="ring"></span>
                {:else if s.state === "failed"}<Glyph name="close" size={10} />{/if}
              </span>
              {stepNames[s.id]}
            </li>
          {/each}
        </ol>

        {#if result?.ok && result.warning}
          <div class="infobar warnbar"><Glyph name="info" /><span class="caption">{result.warning}</span></div>
        {/if}
        {#if view.p.retried && !result}
          <div class="infobar"><Glyph name="refresh" /><span class="caption">{t("Algo falhou no meio da instalação; o Larafim está tentando de novo, de onde parou.")}</span></div>
        {/if}
        {#if error && view.p.hint === "locked"}
          <div class="infobar bad">
            <Glyph name="shield" />
            <span class="caption">{t("O Windows não deixou gravar um arquivo na pasta do projeto. Costuma ser o antivírus ou o Acesso controlado a pastas (comum em Documentos). Tente uma pasta fora de Documentos (na raiz de um disco, por exemplo) ou libere o php.exe do Larafim no antivírus.")}</span>
          </div>
        {:else if error && view.p.hint === "network"}
          <div class="infobar bad"><Glyph name="globe" /><span class="caption">{t("Não deu para baixar os pacotes. Confira a internet (ou o proxy) e tente de novo.")}</span></div>
        {/if}
        {#if error && result?.folder_exists}
          <p class="caption">{t("A pasta {name} ficou incompleta: apague-a antes de tentar de novo.", { name: slug })}</p>
        {/if}

        <div class="expander">
          <button class="btn subtle exp-head" aria-expanded={details} onclick={() => (details = !details)}>
            <Glyph name={details ? "chevronDown" : "chevronRight"} size={12} />
            {t("Detalhes")}
          </button>
          {#if details}
            <pre bind:this={box}>{output.join("\n") || t("Iniciando…")}</pre>
          {/if}
        </div>
      </div>
      <div class="footer">
        {#if result?.ok}
          <button class="btn accent" onclick={() => ondone(result!.path)}>{t("Abrir projeto")}</button>
          <button class="btn" onclick={onclose}>{t("Fechar")}</button>
        {:else if running}
          <span></span>
          <button class="btn" onclick={cancel}>{t("Cancelar")}</button>
        {:else}
          <span></span>
          <button class="btn" onclick={onclose}>{t("Fechar")}</button>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .smoke {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.3);
  }
  .dialog {
    width: 600px;
    max-width: calc(100vw - 48px);
    max-height: calc(100vh - 48px);
    display: flex;
    flex-direction: column;
    border-radius: 8px;
    border: 1px solid var(--stroke);
    background: var(--card);
    box-shadow: var(--overlay-shadow), 0 32px 64px rgb(0 0 0 / 0.19);
    overflow: hidden;
  }
  .content {
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
  }
  h2 {
    margin: 0 0 2px;
    font: 600 20px/28px var(--font-display);
  }
  p {
    margin: 0;
  }
  .name {
    height: 36px;
    font-size: 15px;
  }
  .address {
    margin-top: -6px;
    min-height: 16px;
  }

  /* Linguagem: três botões iguais, com o escolhido marcado. */
  .stacks {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
    outline: none;
  }
  .stack-btn {
    height: 32px;
    border-radius: var(--r-ctrl);
    border: 1px solid var(--ctrl-border);
    border-bottom-color: var(--ctrl-border-bottom);
    background: var(--ctrl);
    color: var(--text);
    font: inherit;
  }
  .stack-btn:hover {
    background: var(--ctrl-hover);
  }
  .stack-btn.on {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
    background: var(--accent-soft);
    font-weight: 600;
  }
  .infobar.need {
    align-items: center;
  }
  .infobar.need .caption {
    flex: 1;
  }

  /* Kits: botões de opção em cartões, como a escolha de layout do Windows. */
  .kits {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: 8px;
    outline: none;
  }
  .kit {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    min-width: 0;
    padding: 10px 10px 9px;
    border-radius: var(--r-card);
    border: 1px solid var(--ctrl-border);
    border-bottom-color: var(--ctrl-border-bottom);
    background: var(--ctrl);
    color: var(--text);
    text-align: left;
    font: inherit;
  }
  .kit:hover {
    background: var(--ctrl-hover);
  }
  .kit:active {
    background: var(--ctrl-press);
  }
  .kit.on {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
    background: var(--accent-soft);
  }
  .kit.on :global(.glyph) {
    color: var(--accent-text);
  }
  .kit-name {
    font-weight: 600;
    font-size: 13px;
  }
  .kit-about {
    font-size: 11px;
    line-height: 14px;
    color: var(--text-2);
  }

  /* Grupo de configurações (cartão com linhas, como em Configurações do Windows). */
  .group {
    border: 1px solid var(--stroke);
    border-radius: var(--r-card);
    background: var(--layer);
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 44px;
    padding: 5px 14px;
  }
  .row + .row {
    border-top: 1px solid var(--stroke);
  }
  .label {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .label.stack {
    flex-direction: column;
    align-items: flex-start;
    gap: 0;
  }
  .label.stack > span:first-child {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .label.stack .caption {
    padding-left: 26px;
  }
  .row > .select {
    width: 240px;
  }
  .pair {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 320px;
    min-width: 0;
  }
  .dir {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
  }
  .warn {
    color: var(--warn);
  }
  .err {
    color: var(--err);
    user-select: text;
  }

  /* Progresso */
  .meter {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 4px;
  }
  .meter > :global(.track) {
    flex: 1;
  }
  .pct {
    width: 40px;
    text-align: right;
    font-variant-numeric: tabular-nums;
    color: var(--text-2);
  }
  .steps {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .steps li {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--text-3);
  }
  .steps li.active {
    color: var(--text);
    font-weight: 600;
  }
  .steps li.done {
    color: var(--text-2);
  }
  .steps li.failed {
    color: var(--err);
  }
  .mark {
    width: 18px;
    height: 18px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 50%;
    border: 1px solid var(--stroke-strong);
  }
  .done .mark {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--accent-fg);
  }
  .failed .mark {
    border-color: var(--err);
    background: var(--err);
    color: #fff;
  }
  .active .mark {
    border: none;
  }
  /* Anel girando (ProgressRing do Windows). */
  .ring {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    border: 2px solid var(--stroke-strong);
    border-top-color: var(--accent);
    animation: spin 0.9s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .section-title {
    margin: 4px 0 -4px;
  }
  .opts {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }
  .summary {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .infobar.warnbar {
    background: transparent;
    border-color: var(--warn);
  }
  .infobar.warnbar :global(.glyph) {
    color: var(--warn);
  }
  .infobar.bad {
    background: transparent;
    border-color: var(--err);
  }
  .infobar.bad :global(.glyph) {
    color: var(--err);
  }
  .infobar .caption {
    user-select: text;
  }
  .expander {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .exp-head {
    align-self: flex-start;
    gap: 8px;
    padding-left: 6px;
  }
  pre {
    margin: 0;
    height: 220px;
    overflow: auto;
    padding: 10px 12px;
    border-radius: var(--r-ctrl);
    background: var(--win-bg);
    border: 1px solid var(--stroke);
    font: 11px/16px var(--mono);
    white-space: pre-wrap;
    user-select: text;
  }
  .footer {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    padding: 20px 24px;
    background: var(--win-bg);
    border-top: 1px solid var(--stroke);
  }
</style>
