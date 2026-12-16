<script lang="ts">
  import { plural, t } from "../lib/i18n.svelte";
  import Glyph from "../lib/Glyph.svelte";
  import Toggle from "../lib/Toggle.svelte";
  import { onEvent } from "../lib/api";
  import { confirm } from "../lib/php";
  import { dockerApi, dockerKey, type DockerAction, type DockerInfo, type DockerService } from "../lib/docker";
  import type { DockerConfig, Project } from "../lib/projects";
  import type { RunResult } from "../lib/tools";

  // Docker Compose do projeto. Só monta com a seção aberta: é aí que o
  // Larafim pergunta ao Docker (nada fica consultando em segundo plano).
  let { project }: { project: Project } = $props();

  let info = $state<DockerInfo | null>(null);
  let loading = $state(false);
  let failure = $state<string | null>(null);
  let busy = $state(false);
  let lines = $state<string[]>([]);
  let showLines = $state(false);
  let logs = $state<{ service: string; result: RunResult } | null>(null);
  let config = $state<DockerConfig | null>(null);

  async function load(file?: string | null) {
    const path = project.path;
    loading = true;
    failure = null;
    try {
      const next = await dockerApi.info(path, file);
      if (path !== project.path) return;
      info = next;
      config = next.config;
      busy = next.busy;
      if (next.busy) {
        lines = next.logs;
        showLines = true;
      }
    } catch (e) {
      if (path === project.path) failure = String(e);
    } finally {
      if (path === project.path) loading = false;
    }
  }

  $effect(() => {
    void project.path;
    info = null;
    lines = [];
    showLines = false;
    logs = null;
    load();
  });

  $effect(() => {
    const key = dockerKey(project.path);
    const offLog = onEvent<{ key: string; line: string }>("node:log", (e) => {
      if (e.key !== key) return;
      lines = [...lines.slice(-199), e.line];
      busy = true;
      showLines = true;
    });
    const offStatus = onEvent<{ key: string; state: string }>("node:status", (e) => {
      if (e.key === key && e.state === "exited") busy = false;
    });
    const offChanged = onEvent<string>("docker:changed", (k) => {
      if (k === key) load(info?.file);
    });
    return () => {
      offLog();
      offStatus();
      offChanged();
    };
  });

  const file = $derived(info?.file ?? null);
  const mode = $derived(config?.mode ?? "manual");
  const allNames = $derived((info?.services ?? []).map((s) => s.name));
  // Selecionados: os salvos (vazio = todos), senão os do dev:infra, senão todos.
  const selected = $derived.by(() => {
    if (config) return config.services.length ? config.services : allNames;
    return info?.suggested.length ? info.suggested.filter((s) => allNames.includes(s)) : allNames;
  });
  const webServices = $derived((info?.services ?? []).filter((s) => s.ports.length > 0));
  const webService = $derived(webServices.find((s) => config?.web_port != null && s.ports.includes(config.web_port)) ?? null);
  const runningCount = $derived((info?.services ?? []).filter((s) => s.state === "running").length);

  async function persist(next: Partial<DockerConfig>) {
    if (!file) return;
    // Primeira vez: guarda a seleção que está na tela (a do dev:infra).
    const base: DockerConfig = config ?? { file, services: selected, mode: "manual", web_port: null };
    let merged: DockerConfig = { ...base, file, ...next };
    // Tudo no Docker: todos os serviços sobem.
    if (next.mode === "full") merged = { ...merged, services: [] };
    if (merged.services.length === allNames.length && allNames.every((n) => merged.services.includes(n))) merged = { ...merged, services: [] };
    if (merged.mode === "full" && merged.web_port == null) {
      const guess = webServices.find((s) => s.name === "web") ?? webServices.find((s) => s.ports.includes(3000)) ?? webServices[0];
      merged = { ...merged, web_port: guess?.ports[0] ?? null };
    }
    if (merged.mode === "full" && merged.web_port == null) {
      failure = t("Nenhum serviço publica uma porta para o domínio.");
      return;
    }
    const previous = config;
    config = merged;
    try {
      await dockerApi.save(project.path, merged);
      failure = null;
    } catch (e) {
      config = previous;
      failure = String(e);
    }
  }

  function toggleService(name: string, on: boolean) {
    const next = on ? [...selected, name] : selected.filter((s) => s !== name);
    persist({ services: allNames.filter((n) => next.includes(n)) });
  }

  async function run(action: DockerAction) {
    if (!file) return;
    if (
      action === "down" &&
      !(await confirm(
        t("Os contêineres e a rede do Compose deste projeto serão removidos. Os volumes (dados dos bancos) ficam."),
        t("Remover contêineres"),
        t("Remover"),
      ))
    )
      return;
    failure = null;
    lines = [];
    showLines = true;
    busy = true;
    try {
      await dockerApi.run(project.path, action, file, action === "down" ? [] : selected);
    } catch (e) {
      busy = false;
      failure = String(e);
    }
  }

  async function showLogs(s: DockerService) {
    if (!file) return;
    try {
      logs = { service: s.name, result: await dockerApi.logs(project.path, file, s.name) };
    } catch (e) {
      failure = String(e);
    }
  }

  const stateLabel = (s: DockerService) => {
    if (s.state === "running") return s.health === "unhealthy" ? t("com problema") : s.health === "starting" ? t("iniciando") : t("rodando");
    if (s.state === "restarting") return t("reiniciando");
    if (s.state === "exited") return t("parado");
    if (s.state === "paused") return t("pausado");
    return s.state ? s.state : t("sem contêiner");
  };
  const dot = (s: DockerService) =>
    s.state === "running" && s.health !== "unhealthy" && s.health !== "starting" ? "ok" : s.state === "running" || s.state === "restarting" ? "warn" : "";

  const modeHint = $derived(
    mode === "infra"
      ? t("Os serviços marcados sobem quando o projeto fica online e param quando ele desliga. O Node continua rodando no Larafim.")
      : mode === "full"
        ? t("Tudo roda no Docker: o Larafim não liga o PHP, o servidor do Node nem os workers, e o domínio vai para a porta do serviço web.")
        : t("O Larafim só sobe e para os serviços pelos botões abaixo."),
  );
</script>

{#if !info}
  <div class="loading caption">
    {#if loading}<span class="spinner"></span>{t("Consultando o Docker…")}{:else if failure}{failure}{/if}
  </div>
{:else if !info.installed}
  <div class="notice">
    <Glyph name="info" size={14} />
    <span class="caption">{t("O Docker não foi encontrado no PATH. Instale o Docker (ou o Docker Desktop) para usar o Compose deste projeto.")}</span>
  </div>
{:else}
  <div class="field">
    <span>{t("Arquivo")}</span>
    {#if info.files.length > 1}
      <div class="select">
        <select
          value={file}
          disabled={busy}
          onchange={async (e) => {
            const f = e.currentTarget.value;
            await load(f);
            if (config) persist({ file: f, services: [], web_port: null });
          }}
        >
          {#each info.files as f (f)}<option value={f}>{f}</option>{/each}
        </select>
      </div>
    {:else}
      <span class="value mono">{file}</span>
    {/if}
  </div>

  <div class="field">
    <span>{t("Modo")}</span>
    <div class="select">
      <select value={mode} disabled={busy || !info.services.length} onchange={(e) => persist({ mode: e.currentTarget.value as DockerConfig["mode"] })}>
        <option value="manual">{t("Só pelos botões")}</option>
        <option value="infra">{t("Junto com o projeto")}</option>
        <option value="full">{t("Tudo no Docker")}</option>
      </select>
    </div>
  </div>
  <p class="caption hint">{modeHint}</p>

  {#if mode === "full"}
    <div class="field">
      <span>{t("Serviço web")}</span>
      <div class="select">
        <select
          value={webService ? `${webService.name}:${config?.web_port}` : ""}
          disabled={busy}
          onchange={(e) => persist({ web_port: Number(e.currentTarget.value.split(":")[1]) })}
        >
          {#if !webService}<option value="">—</option>{/if}
          {#each webServices as s (s.name)}
            {#each s.ports as p (p)}<option value={`${s.name}:${p}`}>{s.name} · {p}</option>{/each}
          {/each}
        </select>
      </div>
    </div>
  {/if}

  {#if info.error}
    <div class="notice">
      <Glyph name="info" size={14} />
      <span class="caption">{info.error}</span>
      <button class="btn small" disabled={loading} onclick={() => load(file)}>{t("Tentar de novo")}</button>
    </div>
  {/if}

  {#if info.services.length}
    <div class="list-head caption">
      <span>{plural(info.services.length, "{n} serviço", "{n} serviços")} · {t("{n} rodando", { n: runningCount })}</span>
      <button class="icon" title={t("Atualizar")} aria-label={t("Atualizar")} disabled={loading} onclick={() => load(file)}>
        <Glyph name="refresh" size={14} />
      </button>
    </div>
    <ul class="services">
      {#each info.services as s (s.name)}
        <li>
          <span class="dot {dot(s)}" title={stateLabel(s)}></span>
          <div class="text">
            <span class="name">
              <strong title={s.name}>{s.name}</strong>
              {#if s.build}<span class="tag" title={t("A primeira subida compila a imagem.")}>build</span>{/if}
            </span>
            <span class="caption">
              {stateLabel(s)}{#if s.ports.length}{" · "}<span class="mono">{s.ports.join(", ")}</span>{/if}
            </span>
          </div>
          {#if s.state}
            <button class="icon" title={t("Ver logs")} aria-label={t("Ver logs")} onclick={() => showLogs(s)}>
              <Glyph name="logs" size={14} />
            </button>
          {/if}
          <Toggle
            label={t("Subir {s}", { s: s.name })}
            checked={selected.includes(s.name)}
            disabled={busy}
            onchange={(v) => toggleService(s.name, v)}
          />
        </li>
      {/each}
    </ul>
  {/if}

  {#each info.conflicts as c (`${c.service}:${c.port}`)}
    <div class="notice">
      <Glyph name="info" size={14} />
      <span class="caption">
        {t("A porta {port} do serviço {service} já está em uso por outro programa (o Redis ou um banco do Larafim, por exemplo).", {
          port: c.port,
          service: c.service,
        })}
      </span>
    </div>
  {/each}

  {#if info.running && info.services.length}
    <div class="actions">
      {#if busy}
        <span class="spinner"></span>
        <span class="caption grow">{t("Docker trabalhando…")}</span>
        <button class="btn" onclick={() => dockerApi.cancel(project.path)}>{t("Cancelar")}</button>
      {:else}
        <button class="btn accent" disabled={!selected.length} onclick={() => run("up")}>
          <Glyph name="play" size={14} />{t("Subir")}
        </button>
        <button class="btn" disabled={!runningCount} onclick={() => run("stop")}>
          <Glyph name="stop" size={14} />{t("Parar")}
        </button>
        <button class="btn subtle" title={t("Remove os contêineres e a rede; os volumes ficam.")} onclick={() => run("down")}>
          <Glyph name="delete" size={14} />{t("Remover contêineres")}
        </button>
      {/if}
    </div>
  {/if}

  {#if failure}
    <div class="notice err">
      <Glyph name="info" size={14} />
      <span class="caption">{failure}</span>
    </div>
  {/if}

  {#if showLines && lines.length}
    <div class="out">
      <div class="out-head caption">
        <span>docker compose</span>
        <button class="icon" title={t("Fechar")} aria-label={t("Fechar")} disabled={busy} onclick={() => (showLines = false)}>
          <Glyph name="close" size={12} />
        </button>
      </div>
      <pre>{lines.slice(-12).join("\n")}</pre>
    </div>
  {/if}

  {#if logs}
    <div class="out" class:err={!logs.result.ok}>
      <div class="out-head caption">
        <span>{t("Logs de {s}", { s: logs.service })}</span>
        <button class="icon" title={t("Fechar")} aria-label={t("Fechar")} onclick={() => (logs = null)}>
          <Glyph name="close" size={12} />
        </button>
      </div>
      <pre>{logs.result.output || t("Sem saída.")}</pre>
    </div>
  {/if}
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 32px;
  }
  .field {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 32px;
  }
  .field .select {
    width: 170px;
  }
  .value {
    color: var(--text-2);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hint {
    margin: -2px 0 4px;
  }
  .list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 4px;
  }
  .services {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  li {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 44px;
    padding: 4px 8px;
    border-radius: var(--r-ctrl);
  }
  li:hover {
    background: var(--subtle-hover);
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-3, var(--stroke));
  }
  .dot.ok {
    background: var(--ok);
  }
  .dot.warn {
    background: var(--warn);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  strong {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag {
    flex: none;
    font-size: 11px;
    line-height: 18px;
    padding: 0 6px;
    border-radius: 9px;
    font-weight: 600;
    background: var(--subtle-hover);
    color: var(--text-2);
  }
  .icon {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border: none;
    border-radius: var(--r-ctrl);
    background: transparent;
    color: var(--text-2);
  }
  .icon:hover:not(:disabled) {
    background: var(--subtle-hover);
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin-top: 6px;
  }
  .actions .btn {
    gap: 6px;
  }
  .grow {
    flex: 1;
  }
  .notice {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
    padding: 6px 6px 6px 10px;
    border-radius: var(--r-ctrl);
    border: 1px solid color-mix(in srgb, var(--warn) 50%, var(--stroke));
    background: color-mix(in srgb, var(--warn) 8%, var(--card));
  }
  .notice > :global(.glyph) {
    flex: none;
    color: var(--warn);
  }
  .notice.err {
    border-color: color-mix(in srgb, var(--err) 50%, var(--stroke));
    background: color-mix(in srgb, var(--err) 10%, var(--card));
  }
  .notice.err > :global(.glyph) {
    color: var(--err);
  }
  .notice .caption {
    flex: 1;
    min-width: 0;
  }
  .notice .btn {
    flex: none;
  }
  .small {
    height: 24px;
    padding: 0 8px;
    font-size: 12px;
  }
  .out {
    margin-top: 6px;
    border-radius: var(--r-ctrl);
    border: 1px solid var(--stroke);
    background: var(--layer);
    overflow: hidden;
  }
  .out.err {
    border-color: color-mix(in srgb, var(--err) 50%, var(--stroke));
  }
  .out-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 2px 2px 2px 10px;
    border-bottom: 1px solid var(--stroke);
  }
  pre {
    margin: 0;
    padding: 8px 10px;
    max-height: 180px;
    overflow: auto;
    font-family: var(--mono);
    font-size: 11px;
    white-space: pre-wrap;
    word-break: break-all;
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
</style>
