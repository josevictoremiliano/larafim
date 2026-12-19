<script lang="ts">
  import { i18n, plural, t } from "../lib/i18n.svelte";
  import { mcpApi, mcpConfigJson, readFeatures, type McpInfo, type McpStatus } from "../lib/mcp";
  import { onEvent } from "../lib/api";
  import { confirm } from "../lib/php";
  import Glyph from "../lib/Glyph.svelte";
  import Toggle from "../lib/Toggle.svelte";
  import { app } from "../lib/state.svelte";
  import SettingRow from "./SettingRow.svelte";

  // MCP: ligar um assistente de IA (VS Code, Claude, Cursor…) ao Larafim
  // pelo servidor local. As funções mostradas são as que o Rust declara.

  let info = $state<McpInfo | null>(null);
  let loadError = $state<string | null>(null);
  let error = $state<string | null>(null);
  // Anúncio para leitores de tela (e confirmação visível no botão).
  let status = $state("");
  let copied = $state(false);
  let opening = $state(false);

  type Kind = "all" | "read" | "change";
  let kind = $state<Kind>("all");
  let query = $state("");

  // O Rust traduz título e descrição ao responder: ao trocar o idioma, pede a
  // lista de novo. A interface troca o idioma antes de o Rust gravar a
  // configuração, então espera a gravação terminar (`app.saving`).
  $effect(() => {
    const lang = i18n.lang;
    if (app.saving) return;
    let current = true;
    loadError = null;
    mcpApi
      .info()
      .then((d) => {
        if (current && lang === i18n.lang) info = d;
      })
      .catch((e) => {
        if (current) loadError = String(e);
      });
    return () => {
      current = false;
    };
  });

  // Canal local: desligado por padrão, a pessoa liga aqui.
  let channel = $state<McpStatus | null>(null);
  let switching = $state(false);
  $effect(() => {
    mcpApi.status().then((s) => (channel = s)).catch(() => {});
    return onEvent<McpStatus>("mcp:status", (s) => (channel = s));
  });

  async function setEnabled(on: boolean) {
    error = null;
    switching = true;
    try {
      channel = await mcpApi.setEnabled(on);
      status = on ? t("MCP ligado.") : t("MCP desligado.");
    } catch (e) {
      error = t("Não deu para mudar o MCP: {e}", { e: String(e) });
    } finally {
      switching = false;
    }
  }

  async function setFullAccess(on: boolean) {
    error = null;
    if (on) {
      const ok = await confirm(
        t("O assistente poderá aplicar mudanças sem a prévia do Larafim, rodar comandos do Artisan nos projetos, trocar e restaurar bancos e ler logs e saídas, que podem conter senhas. Ligue só para assistentes em que você confia."),
        t("Acesso completo"),
        t("Ligar"),
      );
      if (!ok) return;
    }
    switching = true;
    try {
      channel = await mcpApi.setFullAccess(on);
      status = on ? t("Acesso completo ligado.") : t("Acesso completo desligado.");
    } catch (e) {
      error = t("Não deu para mudar o MCP: {e}", { e: String(e) });
    } finally {
      switching = false;
    }
  }

  const json = $derived(info ? mcpConfigJson(info) : null);
  const features = $derived(readFeatures(info?.features));
  const readCount = $derived(features.list.filter((f) => f.read_only).length);
  const changeCount = $derived(features.list.length - readCount);

  // Busca sem acento e sem maiúsculas, no nome, no título e na descrição.
  const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const shown = $derived.by(() => {
    const q = fold(query.trim());
    return features.list.filter(
      (f) =>
        (kind === "all" || (kind === "read") === f.read_only) &&
        (!q || fold(`${f.name} ${f.title} ${f.description}`).includes(q)),
    );
  });
  const filtering = $derived(kind !== "all" || query.trim() !== "");

  async function copy() {
    if (!json) return;
    error = null;
    status = "";
    try {
      await navigator.clipboard.writeText(json + "\n");
      copied = true;
      status = t("Configuração copiada.");
      setTimeout(() => (copied = false), 2000);
    } catch (e) {
      error = t("Não deu para copiar: {e}", { e: String(e) });
    }
  }

  async function openVscode() {
    error = null;
    status = "";
    opening = true;
    try {
      await mcpApi.openVscode();
      status = t("Pedido enviado ao VS Code. Confirme a instalação por lá.");
    } catch (e) {
      error = t("Não deu para abrir o VS Code: {e}", { e: String(e) });
    } finally {
      opening = false;
    }
  }
</script>

<p class="lead caption">
  {t("Deixa um assistente de IA usar o Larafim pelo protocolo MCP, rodando só neste computador.")}
</p>

{#if error}
  <div class="infobar err" role="alert"><Glyph name="info" /><span>{error}</span></div>
{/if}
<p class="sr-status" role="status" aria-live="polite">{status}</p>

{#if channel}
  <SettingRow
    icon="power"
    title={t("Permitir acesso por MCP")}
    description={channel.enabled
      ? t("Assistentes de IA deste computador podem consultar e, com a sua confirmação no cliente, mudar projetos e serviços.")
      : t("Desligado: nenhum assistente de IA alcança o Larafim. Só a lista de projetos salvos fica disponível.")}
  >
    <Toggle label={t("Permitir acesso por MCP")} checked={channel.enabled} disabled={switching} onchange={setEnabled} />
  </SettingRow>
  {#if channel.enabled}
    <SettingRow
      icon="flash"
      title={t("Acesso completo")}
      description={channel.full_access
        ? t("O assistente usa todos os recursos sem prévia obrigatória. Avisos do Windows (administrador e certificado) continuam com você.")
        : t("Desligado: mudanças sensíveis passam por uma prévia, e comandos livres, senhas e saídas ficam bloqueados.")}
    >
      <Toggle label={t("Acesso completo")} checked={channel.full_access} disabled={switching} onchange={setFullAccess} />
    </SettingRow>
  {/if}
  {#if channel.error}
    <div class="infobar err" role="alert"><Glyph name="info" /><span>{channel.error}</span></div>
  {:else if channel.enabled && channel.running_tasks}
    <p class="caption note">
      {plural(channel.running_tasks, "{n} tarefa pedida pelo assistente em andamento.", "{n} tarefas pedidas pelo assistente em andamento.")}
    </p>
  {/if}
{/if}

{#if loadError}
  <div class="infobar err" role="alert"><Glyph name="info" /><span>{loadError}</span></div>
{:else if !info}
  <p class="caption">{t("Carregando…")}</p>
{:else}
  {#if !info.command}
    <div class="infobar warn">
      <Glyph name="info" />
      <span>{t("O servidor MCP não foi encontrado nesta instalação. Atualize ou reinstale o Larafim para usar esta função.")}</span>
    </div>
  {:else}
    <h2 class="subhead">{t("Conectar")}</h2>
    <SettingRow
      icon="openExternal"
      title={t("Adicionar ao VS Code")}
      description={t("Abre o VS Code pedindo para instalar o servidor. Nada muda sem a sua confirmação lá.")}
    >
      <button class="btn accent" disabled={opening} aria-busy={opening} onclick={openVscode}>
        <Glyph name="openExternal" /> {opening ? t("Abrindo…") : t("Adicionar")}
      </button>
    </SettingRow>
    <SettingRow
      icon="code"
      title={t("Outros clientes")}
      description={t("Cole esta configuração no arquivo de MCP do cliente (formato mcpServers, conexão local por stdio).")}
    >
      <button class="btn" onclick={copy}>
        {#if copied}<Glyph name="check" /> {t("Copiado")}{:else}<Glyph name="copy" /> {t("Copiar")}{/if}
      </button>
    </SettingRow>
    <pre class="config card" aria-label={t("Configuração do MCP")}>{json}</pre>
    {#if info.data_home}
      <p class="caption note">
        {t("Instância de teste: a configuração aponta para a pasta de dados {path} (LARAFIM_HOME).", { path: info.data_home })}
      </p>
    {/if}
  {/if}

  <h2 class="subhead">{t("Funções disponíveis")}</h2>
  {#if !features.ok}
    <div class="infobar warn">
      <Glyph name="info" />
      <span>{t("Esta versão do Larafim não informou as funções do servidor MCP.")}</span>
    </div>
  {:else if !features.list.length}
    <p class="caption">{t("O servidor MCP ainda não oferece nenhuma função.")}</p>
  {:else}
    <p class="lead caption">
      {plural(features.list.length, "{n} função", "{n} funções")} ·
      {plural(readCount, "{n} só consulta", "{n} só consultam")} ·
      {plural(changeCount, "{n} pode fazer mudanças", "{n} podem fazer mudanças")}
    </p>
    {#if features.dropped}
      <p class="caption note">
        {plural(features.dropped, "{n} função veio com dados incompletos e não aparece aqui.", "{n} funções vieram com dados incompletos e não aparecem aqui.")}
      </p>
    {/if}

    <div class="filters">
      <input
        class="input search"
        type="search"
        placeholder={t("Buscar função")}
        aria-label={t("Buscar função")}
        bind:value={query}
      />
      <div class="select">
        <select bind:value={kind} aria-label={t("Tipo de função")}>
          <option value="all">{t("Todas")}</option>
          <option value="read">{t("Só consulta")}</option>
          <option value="change">{t("Pode fazer mudanças")}</option>
        </select>
      </div>
    </div>

    {#if shown.length}
      <ul class="features" aria-label={t("Funções disponíveis")}>
        {#each shown as f (f.name)}
          <li class="feature card">
            <span class="icon"><Glyph name={f.read_only ? "search" : "flash"} size={18} /></span>
            <div class="text">
              <span class="title">{f.title}</span>
              {#if f.description}<span class="caption">{f.description}</span>{/if}
              <span class="meta">
                <code class="name">{f.name}</code>
                <span class="badge" class:change={!f.read_only}>{f.read_only ? t("Só consulta") : t("Pode fazer mudanças")}</span>
              </span>
            </div>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="caption">{t("Nenhuma função corresponde à busca.")}</p>
    {/if}
    <!-- Resultado da busca/filtro para leitores de tela (a lista muda sem aviso). -->
    <p class="sr-status" role="status" aria-live="polite">{filtering ? plural(shown.length, "{n} função encontrada", "{n} funções encontradas") : ""}</p>
  {/if}
{/if}

<style>
  .lead {
    margin: -8px 0 12px;
  }
  .subhead {
    margin: 20px 0 8px;
    font: 600 14px/20px var(--font);
  }
  .infobar {
    margin-bottom: 8px;
  }
  .infobar.err :global(.glyph) {
    color: var(--err);
  }
  .infobar.warn :global(.glyph) {
    color: var(--warn);
  }
  .btn :global(.glyph) {
    margin-right: 4px;
  }
  .config {
    margin: 0;
    overflow: auto;
    padding: 12px 14px;
    font: 12px/18px var(--mono);
    white-space: pre;
    user-select: text;
  }
  .note {
    margin: -4px 0 12px;
    overflow-wrap: anywhere;
  }
  .filters {
    display: flex;
    gap: 8px;
    margin-bottom: 8px;
  }
  .search {
    flex: 1;
    min-width: 0;
  }
  .features {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  /* Mesmo visual de SettingRow, mas o nome técnico e a etiqueta ficam embaixo
     do texto: na janela mínima (760 px) eles ao lado espremiam a descrição. */
  .feature {
    display: flex;
    align-items: flex-start;
    gap: 16px;
    padding: 12px 16px;
  }
  .feature .icon {
    width: 20px;
    padding-top: 1px;
    display: flex;
    justify-content: center;
    color: var(--text);
  }
  .feature .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow-wrap: anywhere;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    margin-top: 6px;
  }
  .name {
    font: 12px/16px var(--mono);
    color: var(--text-2);
    user-select: text;
  }
  /* A cor não é o único sinal: o texto diz o tipo. */
  .badge {
    flex: none;
    padding: 2px 8px;
    border: 1px solid var(--stroke-strong);
    border-radius: 10px;
    font-size: 12px;
    line-height: 16px;
    white-space: nowrap;
  }
  .badge.change {
    border-color: var(--warn);
  }
  /* Só para leitores de tela: o botão já mostra "Copiado". */
  .sr-status {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
