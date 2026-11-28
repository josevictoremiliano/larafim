<script lang="ts">
  import { locale, plural, t } from "../lib/i18n.svelte";
  import { diagnosticsApi, type Diagnostics } from "../lib/diagnostics";
  import Glyph from "../lib/Glyph.svelte";
  import { app } from "../lib/state.svelte";
  import Toggle from "../lib/Toggle.svelte";
  import { updates } from "../lib/updates";
  import SettingRow from "./SettingRow.svelte";

  // Diagnóstico: onde ficam os logs do Larafim, modo de depuração e um
  // relatório (sem dados pessoais) para colar ao reportar um problema.

  let info = $state<Diagnostics | null>(null);
  let report = $state<string | null>(null);
  let showReport = $state(false);
  let copied = $state(false);
  let error = $state<string | null>(null);

  const load = () => diagnosticsApi.info().then((d) => (info = d)).catch((e) => (error = String(e)));
  $effect(() => {
    load();
  });

  const total = $derived(info ? info.files.reduce((n, f) => n + f.size, 0) : 0);
  const size = (bytes: number) =>
    bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${(bytes / 1024).toLocaleString(locale(), { maximumFractionDigits: 0 })} KB` : `${(bytes / 1024 / 1024).toLocaleString(locale(), { maximumFractionDigits: 1 })} MB`;

  async function run(action: () => Promise<unknown>) {
    error = null;
    try {
      await action();
    } catch (e) {
      error = String(e);
    }
  }

  async function setDebug(on: boolean) {
    await run(() => app.update({ debug_log: on }));
    load();
  }

  // Gera na hora: o log muda enquanto a pessoa olha.
  async function freshReport() {
    report = await diagnosticsApi.report();
    return report;
  }

  async function toggleReport() {
    showReport = !showReport;
    if (showReport) await run(freshReport);
  }

  async function copy() {
    await run(async () => {
      await navigator.clipboard.writeText(await freshReport());
      copied = true;
      setTimeout(() => (copied = false), 2000);
    });
  }
</script>

{#if error}
  <div class="infobar err"><Glyph name="info" /><span>{error}</span></div>
{/if}

<h2 class="subhead">{t("Logs do Larafim")}</h2>
<SettingRow
  icon="logs"
  title={t("Logs")}
  description={info
    ? `${info.logs_dir} · ${plural(info.files.length, "{n} arquivo", "{n} arquivos")} · ${size(total)}`
    : ""}
>
  <button class="btn" disabled={!info?.files.length} onclick={() => run(diagnosticsApi.openLatest)}>{t("Abrir o de hoje")}</button>
  <button class="btn" onclick={() => run(diagnosticsApi.openFolder)}>{t("Abrir pasta")}</button>
</SettingRow>
{#if app.config}
  <SettingRow
    icon="bug"
    title={t("Modo de depuração")}
    description={info?.env_override
      ? t("Definido pela variável LARAFIM_LOG: o interruptor não muda nada enquanto ela existir.")
      : t("Grava detalhes extras para investigar um problema. Vale na hora, sem reiniciar; deixe desligado no dia a dia.")}
  >
    <span class="caption">{app.config.debug_log ? t("Ativado") : t("Desativado")}</span>
    <Toggle label={t("Modo de depuração")} checked={app.config.debug_log} disabled={info?.env_override} onchange={setDebug} />
  </SettingRow>
{/if}

<h2 class="subhead">{t("Reportar um problema")}</h2>
<SettingRow
  icon="copy"
  title={t("Relatório para suporte")}
  description={t("Versão do Larafim e do Windows, runtimes instalados e as últimas 200 linhas do log. Sua pasta de usuário e seu nome saem trocados por %USERPROFILE% e <usuário>.")}
>
  <button class="btn" aria-expanded={showReport} onclick={toggleReport}>{showReport ? t("Esconder") : t("Ver")}</button>
  <button class="btn accent" onclick={copy}>
    {#if copied}<Glyph name="check" /> {t("Copiado")}{:else}{t("Copiar")}{/if}
  </button>
</SettingRow>
{#if showReport}
  <pre class="report card">{report ?? t("Gerando…")}</pre>
{/if}
<SettingRow
  icon="openExternal"
  title={t("Abrir uma issue no GitHub")}
  description={t("Conte o que aconteceu e cole o relatório. Ative o modo de depuração e repita o problema antes, se puder.")}
>
  <button class="btn" onclick={() => run(() => updates.openLink("issues"))}><Glyph name="openExternal" /> {t("Abrir")}</button>
</SettingRow>

<style>
  .subhead {
    margin: 28px 0 8px;
    font: 600 14px/20px var(--font);
  }
  .subhead:first-of-type {
    margin-top: 0;
  }
  .infobar.err {
    margin-bottom: 8px;
  }
  .infobar.err :global(.glyph) {
    color: var(--err);
  }
  .btn :global(.glyph) {
    margin-right: 4px;
  }
  .report {
    margin: 0;
    max-height: 280px;
    overflow: auto;
    padding: 12px 14px;
    font: 11px/16px var(--mono);
    white-space: pre-wrap;
    word-break: break-all;
    user-select: text;
  }
</style>
