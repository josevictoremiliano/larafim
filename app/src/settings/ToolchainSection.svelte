<script lang="ts">
  import { onEvent } from "../lib/api";
  import { locale, t } from "../lib/i18n.svelte";
  import Glyph from "../lib/Glyph.svelte";
  import { confirm } from "../lib/php";
  import ProgressBar from "../lib/ProgressBar.svelte";
  import { toolchainApi, type ToolchainOverview, type ToolDone, type ToolId, type ToolProgress, type ToolRow } from "../lib/toolchain";
  import SettingRow from "./SettingRow.svelte";

  let overview = $state<ToolchainOverview | null>(null);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let progress = $state<Partial<Record<ToolId, { received: number; total: number | null } | "starting">>>({});
  let errors = $state<Partial<Record<ToolId, string>>>({});

  async function load(refresh = false) {
    loading = true;
    try {
      overview = await toolchainApi.overview(refresh);
      loadError = overview.catalog_error;
      // Instalação começada em outra janela ou pelo MCP.
      for (const row of overview.tools) if (row.installing) progress[row.id] ??= "starting";
    } catch (e) {
      loadError = String(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    load();
    const stops = [
      onEvent<ToolProgress>("toolchain:progress", (p) => (progress[p.id] = { received: p.received, total: p.total })),
      onEvent<ToolDone>("toolchain:done", (d) => {
        delete progress[d.id];
        if (d.ok) delete errors[d.id];
        else if (d.error) errors[d.id] = d.error;
        load();
      }),
    ];
    return () => stops.forEach((s) => s());
  });

  async function install(id: ToolId) {
    delete errors[id];
    progress[id] = "starting";
    try {
      await toolchainApi.install(id);
    } catch (e) {
      delete progress[id];
      errors[id] = String(e);
    }
  }

  async function remove(row: ToolRow) {
    const text = row.id === "go" ? t("Remover o Go do Larafim? Os projetos Laravel Go passam a precisar de outro no PATH.") : t("Remover a CLI do Laravel do Larafim?");
    if (!(await confirm(text, t("Remover {name}", { name: row.label }), t("Remover")))) return;
    delete errors[row.id];
    try {
      await toolchainApi.remove(row.id);
    } catch (e) {
      errors[row.id] = String(e);
    }
    load();
  }

  function describe(row: ToolRow): string {
    if (row.installed) return row.update_available ? t("{v} instalada · {n} disponível", { v: row.installed, n: row.latest ?? "" }) : t("{v} instalada", { v: row.installed });
    if (row.on_path) return t("Usando a do PATH: {path}", { path: row.on_path });
    return row.latest ? t("Não instalado · {v} disponível", { v: row.latest }) : t("Não instalado");
  }

  const mb = (n: number) => (n / 1024 / 1024).toLocaleString(locale(), { maximumFractionDigits: 1 });
  const rust = $derived(overview?.rust);
</script>

<h1>{t("Go e Rust")}</h1>
<p class="lead caption">
  {t("Para projetos Laravel Go e Laravel Rust. O Go vem de go.dev e a CLI do Laravel do GitHub oficial, conferidos pelo SHA-256.")}
</p>

{#if loadError}
  <div class="infobar warn">
    <Glyph name="info" />
    <span>{t("Não foi possível consultar as versões ({error}).", { error: loadError })}</span>
    <button class="btn" onclick={() => load(true)}>{t("Tentar de novo")}</button>
  </div>
{/if}

{#if overview}
  {#each overview.tools as row (row.id)}
    {@const p = progress[row.id]}
    <SettingRow icon={row.id === "go" ? "code" : "terminal"} title={row.label} description={describe(row)}>
      {#if p}
        <div class="progress">
          <span class="caption">{p === "starting" ? t("Preparando…") : p.total && p.received >= p.total ? t("Instalando…") : p.total ? t("Baixando {a} de {b} MB", { a: mb(p.received), b: mb(p.total) }) : t("Baixando {a} MB", { a: mb(p.received) })}</span>
          <ProgressBar value={p === "starting" || !p.total || p.received >= p.total ? null : p.received / p.total} />
        </div>
        <button class="btn subtle icon" title={t("Cancelar")} onclick={() => toolchainApi.cancel(row.id)}><Glyph name="close" size={12} /></button>
      {:else if row.installed}
        {#if row.update_available}<button class="btn accent" onclick={() => install(row.id)}>{t("Atualizar")}</button>{/if}
        <button class="btn subtle icon" title={t("Remover")} onclick={() => remove(row)}><Glyph name="delete" /></button>
      {:else if row.latest}
        <button class="btn" onclick={() => install(row.id)}>{t("Instalar")}</button>
      {/if}
    </SettingRow>
    {#if errors[row.id]}
      <div class="infobar error" role="alert"><Glyph name="info" /><span>{errors[row.id]}</span></div>
    {/if}
  {/each}

  <SettingRow
    icon="package"
    title="Rust"
    description={rust?.version ? t("{v}, do PATH", { v: rust.version }) : t("Não encontrado no PATH. O Larafim não instala o Rust: use o rustup, o instalador oficial, e abra o Larafim de novo.")}
  >
    {#if !rust?.version}<button class="btn" onclick={() => toolchainApi.help("rust")}>{t("Abrir página do Rust")}</button>{/if}
  </SettingRow>
  {#if rust?.cpp_tools === false}
    <div class="infobar warn">
      <Glyph name="info" />
      <span>{t("As ferramentas C++ da Microsoft não foram encontradas. Sem elas o Rust não compila no Windows: instale \"Desenvolvimento para desktop com C++\".")}</span>
      <button class="btn" onclick={() => toolchainApi.help("cpp")}>{t("Abrir página da Microsoft")}</button>
    </div>
  {/if}

  <button class="btn subtle check" onclick={() => load(true)} disabled={loading}><Glyph name="refresh" size={12} /> {t("Verificar atualizações")}</button>
  <p class="caption">
    {t("Com eles instalados, os atalhos do terminal ganham go, gofmt e laravel. Eles vêm antes de outros iguais no PATH do seu usuário, como o laravel do Herd ou do Composer, mas não dos que estão no PATH do sistema.")}
  </p>
{:else if loading}
  <div class="loading"><ProgressBar /></div>
{/if}

<style>
  h1 {
    margin: 0 0 16px;
    font: 600 28px/36px var(--font-display);
  }
  .lead {
    margin: -8px 0 12px;
  }
  .infobar {
    align-items: center;
  }
  .infobar span {
    flex: 1;
  }
  .infobar.warn {
    background: color-mix(in srgb, var(--warn) 12%, var(--card));
  }
  .progress {
    width: 200px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .check {
    align-self: flex-start;
    margin-top: 12px;
    font-size: 12px;
    color: var(--text-2);
  }
  .loading {
    width: 200px;
  }
</style>
