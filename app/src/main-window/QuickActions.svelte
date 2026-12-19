<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import Glyph, { type GlyphName } from "../lib/Glyph.svelte";
  import type { Project } from "../lib/projects";
  import { toolsApi, type NodeQuickInfo, type RunResult, type RunTool } from "../lib/tools";

  // Comandos do projeto: um clique roda (com o PHP e o Node dele), sem abrir
  // terminal. Uma aba por ferramenta; a saída da última ação fica embaixo.
  let { project }: { project: Project } = $props();

  type Tool = RunTool;
  type Action = { tool: Tool; command: string; label: string; icon: GlyphName };

  const artisan = $derived<Action[]>([
    { tool: "artisan", command: "migrate", label: t("Migrar"), icon: "database" },
    { tool: "artisan", command: "migrate --seed", label: t("Migrar com seed"), icon: "database" },
    { tool: "artisan", command: "cache:clear", label: t("Limpar cache"), icon: "brush" },
    { tool: "artisan", command: "optimize:clear", label: t("Limpar otimizações"), icon: "layers" },
  ]);
  const composer = $derived<Action[]>([
    { tool: "composer", command: "install", label: t("Instalar dependências"), icon: "package" },
    { tool: "composer", command: "dump-autoload", label: t("Atualizar autoload"), icon: "refresh" },
  ]);

  let running = $state<string | null>(null);
  let last = $state<{ id: string; title: string; result: RunResult | null; error: string | null } | null>(null);
  let showOutput = $state(false);
  let custom = $state("");

  // Node: scripts do package.json e situação do node_modules (lidos ao abrir).
  let node = $state<NodeQuickInfo | null>(null);
  function loadNode(path: string) {
    toolsApi
      .nodeQuickInfo(path)
      .then((info) => {
        if (project.path === path) node = info;
      })
      .catch(() => {
        if (project.path === path) node = null;
      });
  }

  // Outro projeto: limpa o resultado anterior.
  $effect(() => {
    void project.path;
    last = null;
    custom = "";
    showOutput = false;
    node = null;
    showAll = false;
    if (project.has_node) loadNode(project.path);
  });

  const scriptIcon = (name: string): GlyphName => {
    const n = name.toLowerCase();
    if (n.startsWith("build") || n.startsWith("compile")) return "package";
    if (n.startsWith("test") || n.startsWith("e2e")) return "bug";
    if (n.startsWith("lint") || n.includes("check")) return "check";
    if (n.startsWith("format") || n.startsWith("prettier")) return "brush";
    if (n.startsWith("db") || n.includes("migrate") || n.includes("prisma")) return "database";
    return "play";
  };
  const nodeActions = $derived<Action[]>(
    (node?.scripts ?? []).map((s) => ({ tool: "node-script", command: s, label: s, icon: scriptIcon(s) })),
  );
  const installAction = $derived<Action | null>(
    node ? { tool: "node-install", command: "install", label: t("Instalar dependências"), icon: "package" } : null,
  );

  type Tab = "artisan" | "composer" | "node";
  const tabs = $derived<{ id: Tab; label: string }[]>([
    ...(project.kind === "laravel" ? [{ id: "artisan" as const, label: "Laravel" }] : []),
    ...(project.kind !== "node" ? [{ id: "composer" as const, label: "Composer" }] : []),
    ...(node && node.deps !== "none" ? [{ id: "node" as const, label: "Node" }] : []),
  ]);
  let picked = $state<Tab | null>(null);
  const tab = $derived(tabs.find((x) => x.id === picked)?.id ?? tabs[0]?.id ?? null);

  // Muitos scripts viram um paredão: mostra os primeiros e o resto a pedido.
  const FEW = 6;
  let showAll = $state(false);
  const nodeShown = $derived(showAll || nodeActions.length <= FEW + 1 ? nodeActions : nodeActions.slice(0, FEW));

  function tabKey(e: KeyboardEvent) {
    const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (!step || !tab) return;
    e.preventDefault();
    const i = tabs.findIndex((x) => x.id === tab);
    picked = tabs[(i + step + tabs.length) % tabs.length].id;
    const list = (e.currentTarget as HTMLElement).parentElement;
    list?.querySelectorAll<HTMLElement>("[role=tab]")[tabs.findIndex((x) => x.id === picked)]?.focus();
  }

  const idOf = (tool: Tool, command: string) => `${tool}:${command}`;

  async function run(tool: Tool, command: string) {
    const cmd = command.trim();
    if (!cmd || running) return;
    const id = idOf(tool, cmd);
    const path = project.path;
    running = id;
    const title = titleOf(tool, cmd);
    try {
      const result = await toolsApi.projectRun(path, tool, cmd);
      if (project.path !== path) return;
      last = { id, title, result, error: null };
      // Instalou: o aviso de dependências some.
      if (tool === "node-install" && result.ok) loadNode(path);
      // Falhou: já mostra a saída para ver o motivo.
      showOutput = !result.ok;
    } catch (e) {
      if (project.path !== path) return;
      last = { id, title, result: null, error: String(e) };
      showOutput = false;
    } finally {
      running = null;
    }
  }

  function titleOf(tool: Tool, cmd: string) {
    if (tool === "artisan") return `php artisan ${cmd}`;
    if (tool === "composer") return `composer ${cmd}`;
    if (tool === "node-install") return `${node?.manager ?? "npm"} install`;
    return `${node?.manager ?? "npm"} run ${cmd}`;
  }

  function stateOf(a: Action): "running" | "ok" | "err" | null {
    const id = idOf(a.tool, a.command);
    if (running === id) return "running";
    if (last?.id !== id) return null;
    return last.result?.ok ? "ok" : "err";
  }

  const seconds = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1).replace(".", ",")} s`);
</script>

{#snippet row(a: Action)}
  {@const s = stateOf(a)}
  {@const command = titleOf(a.tool, a.command)}
  <button class="action" class:err={s === "err"} disabled={!!running} title={command} onclick={() => run(a.tool, a.command)}>
    <Glyph name={a.icon} />
    <span class="label">{a.label}</span>
    {#if s === "running"}
      <span class="spinner" aria-label={t("Rodando…")}></span>
    {:else if s === "ok"}
      <span class="done"><Glyph name="check" size={14} /></span>
    {:else if a.label !== a.command}
      <span class="command mono">{a.tool === "node-install" ? `${node?.manager ?? "npm"} install` : a.command}</span>
    {/if}
  </button>
{/snippet}

<div class="actions">
  {#if tabs.length > 1}
    <div class="tabs" role="tablist" aria-label={t("Comandos")}>
      {#each tabs as x (x.id)}
        <button role="tab" aria-selected={tab === x.id} tabindex={tab === x.id ? 0 : -1} onclick={() => (picked = x.id)} onkeydown={tabKey}>{x.label}</button>
      {/each}
    </div>
  {/if}

  {#if tab === "artisan"}
    <div class="list">
      {#each artisan as a (a.command)}{@render row(a)}{/each}
    </div>
    <form class="custom" onsubmit={(e) => (e.preventDefault(), run("artisan", custom))}>
      <input class="input mono" bind:value={custom} placeholder="php artisan …" spellcheck="false" autocomplete="off" aria-label={t("Comando do artisan")} />
      <button class="btn icon" type="submit" disabled={!!running || !custom.trim()} title={t("Executar")}>
        {#if running === idOf("artisan", custom.trim())}<span class="spinner"></span>{:else}<Glyph name="play" />{/if}
      </button>
    </form>
  {:else if tab === "composer"}
    <div class="list">
      {#each composer as a (a.command)}{@render row(a)}{/each}
    </div>
  {:else if tab === "node" && node}
    {#if !node.manager_found}
      <div class="notice">
        <Glyph name="info" size={14} />
        <span class="caption">{t("O projeto usa o {pm}, que não foi encontrado no PATH.", { pm: node.manager })}</span>
      </div>
    {:else}
      {#if (node.deps === "missing" || node.deps === "stale") && installAction}
        <div class="notice">
          <Glyph name="info" size={14} />
          <span class="caption">
            {node.deps === "missing"
              ? t("As dependências não estão instaladas (sem node_modules).")
              : t("O package.json ou o lockfile mudou depois da última instalação.")}
          </span>
          <button class="btn small" disabled={!!running} title={`${node.manager} install`} onclick={() => run("node-install", "install")}>
            {#if running === idOf("node-install", "install")}<span class="spinner"></span>{/if}
            {t("Instalar")}
          </button>
        </div>
      {/if}
      <div class="list">
        {#if installAction && node.deps === "ok"}{@render row(installAction)}{/if}
        {#each nodeShown as a (a.command)}{@render row(a)}{/each}
      </div>
      {#if nodeShown.length < nodeActions.length}
        <button class="btn subtle more" onclick={() => (showAll = true)}>
          {t("Mostrar mais {n}", { n: nodeActions.length - nodeShown.length })}
        </button>
      {/if}
    {/if}
  {/if}

  {#if last}
    <div class="result" class:err={!!last.error || !last.result?.ok}>
      <div class="result-head">
        <Glyph name={last.result?.ok ? "check" : "info"} size={14} />
        <span class="mono title" title={last.title}>{last.title}</span>
        {#if last.result}
          <span class="caption">{last.result.ok ? seconds(last.result.millis) : t("falhou")}</span>
          {#if last.result.output}
            <button class="btn subtle small" onclick={() => (showOutput = !showOutput)}>
              {showOutput ? t("Ocultar") : t("Saída")}
            </button>
          {/if}
        {/if}
        <button class="btn subtle icon small" title={t("Fechar")} onclick={() => (last = null)}><Glyph name="close" size={12} /></button>
      </div>
      {#if last.error}<p class="caption">{last.error}</p>{/if}
      {#if showOutput && last.result?.output}<pre>{last.result.output}</pre>{/if}
    </div>
  {/if}
</div>

<style>
  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  /* Abas no estilo do Windows 11: texto com a linha de destaque embaixo. */
  .tabs {
    display: flex;
    gap: 4px;
    margin: 0 -4px;
  }
  .tabs button {
    position: relative;
    height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--r-ctrl);
    background: transparent;
    color: var(--text-2);
  }
  .tabs button:hover {
    background: var(--subtle-hover);
  }
  .tabs button[aria-selected="true"] {
    color: var(--text);
    font-weight: 600;
  }
  .tabs button[aria-selected="true"]::after {
    content: "";
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 2px;
    height: 3px;
    border-radius: 2px;
    background: var(--accent);
  }
  .list {
    display: flex;
    flex-direction: column;
    margin: 0 -8px;
  }
  .action {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    min-height: 34px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-ctrl);
    background: transparent;
    text-align: left;
  }
  .action:hover:not(:disabled) {
    background: var(--subtle-hover);
  }
  .action:active:not(:disabled) {
    background: var(--subtle-press);
  }
  .action:disabled {
    color: var(--text-2);
  }
  .action:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .action > :global(.glyph:first-child) {
    color: var(--text-2);
  }
  .action.err,
  .action.err > :global(.glyph:first-child) {
    color: var(--err);
  }
  .label {
    flex: 1 0 auto;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  /* O comando real é só apoio: ele cede espaço antes do nome. */
  .command {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--text-3);
  }
  .done {
    display: inline-flex;
    color: var(--ok);
  }
  .more {
    align-self: flex-start;
    height: 28px;
    margin-left: -8px;
    padding: 0 8px;
    color: var(--accent-text);
    font-size: 12px;
  }
  .notice {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 6px 6px 10px;
    border-radius: var(--r-ctrl);
    border: 1px solid color-mix(in srgb, var(--warn) 50%, var(--stroke));
    background: color-mix(in srgb, var(--warn) 8%, var(--card));
  }
  .notice > :global(.glyph) {
    color: var(--warn);
    flex: none;
  }
  .notice .caption {
    flex: 1;
    min-width: 0;
  }
  .notice .btn {
    flex: none;
    gap: 6px;
  }
  .custom {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .custom input {
    flex: 1;
    min-width: 0;
    font-size: 12px;
  }
  .spinner {
    flex: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid var(--stroke);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .result {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 6px 6px 6px 10px;
    border-radius: var(--r-ctrl);
    border: 1px solid var(--stroke);
    background: color-mix(in srgb, var(--ok) 8%, var(--card));
  }
  .result.err {
    background: color-mix(in srgb, var(--err) 10%, var(--card));
  }
  .result-head {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .result-head > :global(.glyph:first-child) {
    color: var(--ok);
  }
  .result.err .result-head > :global(.glyph:first-child) {
    color: var(--err);
  }
  .title {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .small {
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    font-size: 12px;
  }
  .result p {
    margin: 0;
    user-select: text;
  }
  pre {
    margin: 0;
    max-height: 180px;
    overflow: auto;
    padding: 8px;
    border-radius: var(--r-ctrl);
    background: var(--win-bg);
    border: 1px solid var(--stroke);
    font: 11px/16px var(--mono);
    white-space: pre-wrap;
    user-select: text;
  }
</style>
