<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import { api, onEvent } from "../lib/api";
  import { pickFolder } from "../lib/folders";
  import Glyph, { type GlyphName } from "../lib/Glyph.svelte";
  import ProgressBar from "../lib/ProgressBar.svelte";
  import Toggle from "../lib/Toggle.svelte";
  import type { DevLog } from "../lib/node";
  import {
    NodeProgress,
    nodeCreateApi,
    stepsFor,
    type Manager,
    type NodeCreated,
    type NodeKind,
    type NodeStepId,
    type NodeTemplate,
  } from "../lib/nodeCreate";
  import { app } from "../lib/state.svelte";

  // Assistente: criar um projeto Node novo (front-end ou back-end) com o
  // gerador oficial do framework, já cadastrado no Larafim com o servidor
  // do Node ligado. Mesmo formato do "Novo Laravel".
  let { onclose, ondone }: { onclose: () => void; ondone: (path: string) => void } = $props();

  let name = $state("");
  // svelte-ignore state_referenced_locally
  let root = $state(app.config?.roots[0] ?? "");
  let kind = $state<NodeKind>("frontend");
  let templateId = $state("vite-react");
  let manager = $state<Manager>("npm");
  let typescript = $state(true);
  let git = $state(false);
  let optionsOpen = $state(false);

  let templates = $state<NodeTemplate[]>([]);
  let managers = $state<Manager[]>(["npm"]);
  let nodeMajor = $state<number | null>(null);
  let loaded = $state(false);

  // Lembra as escolhas da última vez (só conveniência).
  const PREFS = "larafim:new-node";
  let saved: { kind?: string; template?: string; manager?: string; typescript?: boolean; git?: boolean } = {};
  try {
    saved = JSON.parse(localStorage.getItem(PREFS) ?? "{}");
  } catch {
    /* sem armazenamento: fica com os padrões */
  }
  function savePrefs() {
    try {
      localStorage.setItem(PREFS, JSON.stringify({ kind, template: templateId, manager, typescript, git }));
    } catch {
      /* idem */
    }
  }

  const visible = $derived(templates.filter((tpl) => tpl.kind === kind));
  const template = $derived(templates.find((tpl) => tpl.id === templateId) ?? null);
  const icons: Record<string, GlyphName> = {
    "vite-react": "layers",
    "vite-vue": "layers",
    "vite-svelte": "layers",
    "vite-vanilla": "flash",
    next: "globe",
    sveltekit: "globe",
    astro: "brush",
    express: "server",
    fastify: "flash",
    hono: "server",
    nestjs: "apps",
  };

  let key = $state<string | null>(null);
  let output = $state<string[]>([]);
  let result = $state<NodeCreated | null>(null);
  let error = $state<string | null>(null);
  let progress = $state<NodeProgress | null>(null);
  // NodeProgress é uma classe comum: `tick` avisa o Svelte que ela mudou.
  let tick = $state(0);
  let now = $state(Date.now());
  let details = $state(false);
  let box = $state<HTMLPreElement>();
  let nameInput = $state<HTMLInputElement>();

  $effect(() => {
    nameInput?.focus();
  });

  $effect(() => {
    nodeCreateApi
      .info()
      .then((info) => {
        templates = info.templates;
        managers = info.managers.length ? info.managers : ["npm"];
        nodeMajor = info.node_major;
        // Preferências só se ainda valem (o modelo pode ter saído do catálogo).
        const tpl = info.templates.find((x) => x.id === saved.template);
        if (tpl) {
          kind = tpl.kind;
          templateId = tpl.id;
        }
        if (managers.includes(saved.manager as Manager)) manager = saved.manager as Manager;
        if (typeof saved.typescript === "boolean") typescript = saved.typescript;
        if (typeof saved.git === "boolean") git = saved.git;
        loaded = true;
      })
      .catch((e) => (error = String(e)));
    // As etapas depois da primeira rodam com `{key}#n` (ver node_create.rs).
    const mine = (k: string) => key !== null && (k === key || k.startsWith(`${key}#`));
    const stops = [
      onEvent<DevLog>("node:log", (l) => {
        if (!mine(l.key) || !progress) return;
        const shown = progress.feed(l.line);
        if (shown !== null) output = [...output.slice(-799), shown];
        tick++;
      }),
      onEvent<NodeCreated>("node:created", (c) => {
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

  const slug = $derived(
    name
      .trim()
      .toLowerCase()
      .normalize("NFD")
      .replace(/[̀-ͯ]/g, "")
      .replace(/[^a-z0-9_-]+/g, "-")
      .replace(/^[-_]+|-+$/g, ""),
  );
  const running = $derived(key !== null && result === null && !error);
  const nodeTooOld = $derived(!!template && nodeMajor !== null && nodeMajor < template.node_min);
  const ready = $derived(!!slug && !!root && !!template && nodeMajor !== null && !nodeTooOld);
  const usesTs = $derived(!template || !template.language_choice || typescript);

  const summary = $derived(
    [usesTs ? "TypeScript" : "JavaScript", manager, git && "Git"].filter(Boolean).join(" · "),
  );

  const view = $derived.by(() => {
    void tick;
    if (!progress) return null;
    return { value: progress.value(now), steps: progress.steps(), current: progress.current };
  });

  const stepNames: Record<NodeStepId, string> = $derived({
    scaffold: t("Gerar o projeto"),
    install: t("Instalar as dependências"),
    git: t("Criar o repositório Git"),
    register: t("Adicionar ao Larafim"),
  });

  function switchKind(k: NodeKind) {
    kind = k;
    if (template?.kind !== k) templateId = templates.find((x) => x.kind === k)?.id ?? "";
  }

  async function create() {
    if (!template) return;
    error = null;
    result = null;
    output = [];
    details = false;
    progress = new NodeProgress(stepsFor(template.id, git));
    tick++;
    savePrefs();
    try {
      key = await nodeCreateApi.create({ name: slug, root, template: template.id, manager, typescript: usesTs, git });
    } catch (e) {
      error = String(e);
      key = null;
      progress = null;
    }
  }

  async function cancel() {
    if (key) await nodeCreateApi.cancel(key).catch(() => {});
  }

  async function chooseRoot() {
    const dir = await pickFolder(t("Onde criar o projeto"));
    if (dir) root = dir;
  }

  // Setas no grupo de modelos, como um grupo de botões de opção do Windows.
  function cardKeys(e: KeyboardEvent) {
    const dir = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!dir || !visible.length) return;
    e.preventDefault();
    const i = visible.findIndex((x) => x.id === templateId);
    templateId = visible[(i + dir + visible.length) % visible.length].id;
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-tpl="${templateId}"]`)?.focus();
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && !running && onclose()} />

<div class="smoke" role="presentation" onclick={(e) => e.target === e.currentTarget && !running && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="nn-title">
    {#if key === null}
      <div class="content">
        <div>
          <h2 id="nn-title">{t("Novo projeto Node")}</h2>
          <p class="caption">{t("Com o gerador oficial de cada framework, na versão mais nova.")}</p>
        </div>

        <input class="input name" bind:this={nameInput} bind:value={name} placeholder={t("Nome do projeto")} aria-label={t("Nome")}
          onkeydown={(e) => e.key === "Enter" && ready && create()} />
        <p class="caption address">
          {#if slug && app.config}{t("Endereço:")} <span class="mono">http://{slug}.{app.config.tld}</span>{:else}&nbsp;{/if}
        </p>

        <div class="tabs" role="tablist" aria-label={t("Tipo de projeto")}>
          <button role="tab" class="tab" class:active={kind === "frontend"} aria-selected={kind === "frontend"} onclick={() => switchKind("frontend")}>
            <Glyph name="globe" size={14} />{t("Front-end")}
          </button>
          <button role="tab" class="tab" class:active={kind === "backend"} aria-selected={kind === "backend"} onclick={() => switchKind("backend")}>
            <Glyph name="server" size={14} />{t("Back-end")}
          </button>
        </div>

        <div class="cards" role="radiogroup" aria-label={t("Framework")} tabindex="-1" onkeydown={cardKeys}>
          {#each visible as tpl (tpl.id)}
            <button
              class="card-opt"
              class:on={tpl.id === templateId}
              role="radio"
              aria-checked={tpl.id === templateId}
              tabindex={tpl.id === templateId ? 0 : -1}
              data-tpl={tpl.id}
              onclick={() => (templateId = tpl.id)}
            >
              <Glyph name={icons[tpl.id] ?? "code"} size={18} />
              <span class="card-name">{tpl.label}</span>
              <span class="card-about">{tpl.about}</span>
            </button>
          {/each}
        </div>

        <div class="opts">
          <button class="btn subtle exp-head" aria-expanded={optionsOpen} onclick={() => (optionsOpen = !optionsOpen)}>
            <Glyph name={optionsOpen ? "chevronDown" : "chevronRight"} size={12} />
            {t("Opções")}
          </button>
          {#if !optionsOpen}<span class="caption summary" title={root}>{summary}</span>{/if}
        </div>

        {#if optionsOpen}
          <div class="group">
            <div class="row">
              <span class="label"><Glyph name="code" />{t("Linguagem")}</span>
              <div class="select">
                <select
                  value={usesTs ? "ts" : "js"}
                  disabled={!template?.language_choice}
                  onchange={(e) => (typescript = e.currentTarget.value === "ts")}
                >
                  <option value="ts">TypeScript</option>
                  <option value="js">JavaScript</option>
                </select>
              </div>
            </div>
            <div class="row">
              <span class="label stack">
                <span><Glyph name="package" />{t("Gerenciador de pacotes")}</span>
                {#if managers.length === 1}<span class="caption">{t("Só o npm foi encontrado.")}</span>{/if}
              </span>
              <div class="select">
                <select bind:value={manager}>
                  {#each managers as m (m)}<option value={m}>{m}</option>{/each}
                </select>
              </div>
            </div>
            <div class="row">
              <span class="label"><Glyph name="folder" />{t("Pasta")}</span>
              <span class="pair">
                <span class="caption dir" title={root}>{root || t("Escolha…")}</span>
                <button class="btn" onclick={chooseRoot}>{t("Escolher…")}</button>
              </span>
            </div>
            <div class="row">
              <span class="label stack">
                <span><Glyph name="logs" />{t("Repositório Git")}</span>
                <span class="caption">{t("git init e um commit inicial.")}</span>
              </span>
              <Toggle checked={git} label={t("Repositório Git")} onchange={(v) => (git = v)} />
            </div>
          </div>
        {/if}

        {#if loaded && nodeMajor === null}
          <div class="infobar warnbar">
            <Glyph name="info" />
            <span class="caption">{t("Instale o Node.js para criar projetos Node.")}</span>
            <button class="btn" onclick={() => api.openSettings("node")}>{t("Instalar Node.js")}</button>
          </div>
        {:else if nodeTooOld && template}
          <div class="infobar warnbar">
            <Glyph name="info" />
            <span class="caption">{t("O {fw} precisa do Node {v} ou mais novo.", { fw: template.label, v: template.node_min })}</span>
            <button class="btn" onclick={() => api.openSettings("node")}>{t("Ver versões")}</button>
          </div>
        {:else}
          <p class="caption">{t("O servidor do Node já vem ligado no projeto criado.")}</p>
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
          <h2 id="nn-title">
            {#if result?.ok}{t("Projeto criado")}{:else if error}{t("Não deu certo")}{:else}{t("Criando {name}", { name: slug })}{/if}
          </h2>
          <p class="caption">
            {#if result?.ok}
              {t("Pronto! O projeto {name} já está na lista.", { name: slug })}
            {:else if error}
              {error}
            {:else}
              {stepNames[view.current]}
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
        {#if error}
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

  /* Front-end / Back-end: seletor segmentado. */
  .tabs {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: var(--r-ctrl);
    background: var(--layer);
    border: 1px solid var(--stroke);
  }
  .tab {
    flex: 1;
    height: 30px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border: 1px solid transparent;
    border-radius: calc(var(--r-ctrl) - 1px);
    background: transparent;
    color: var(--text-2);
    font: inherit;
  }
  .tab:hover {
    background: var(--subtle-hover);
  }
  .tab.active {
    background: var(--card);
    border-color: var(--stroke);
    color: var(--text);
    font-weight: 600;
  }

  /* Modelos: botões de opção em cartões, como no "Novo Laravel". */
  .cards {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    align-content: start;
    gap: 8px;
    /* Duas linhas sempre: a janela não muda de altura ao trocar de tipo. */
    min-height: 142px;
    outline: none;
  }
  .card-opt {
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
  .card-opt:hover {
    background: var(--ctrl-hover);
  }
  .card-opt:active {
    background: var(--ctrl-press);
  }
  .card-opt.on {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
    background: var(--accent-soft);
  }
  .card-opt.on :global(.glyph) {
    color: var(--accent-text);
  }
  .card-name {
    font-weight: 600;
    font-size: 13px;
  }
  .card-about {
    font-size: 11px;
    line-height: 14px;
    color: var(--text-2);
  }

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
  .err {
    color: var(--err);
    user-select: text;
  }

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
  .infobar .caption {
    flex: 1;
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
