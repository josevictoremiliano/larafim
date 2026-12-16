<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import Glyph, { type GlyphName } from "../lib/Glyph.svelte";
  import type { PackageRole, Project, Workspace } from "../lib/projects";

  // Pacotes do monorepo: mostra como o projeto está dividido e deixa escolher
  // qual deles o servidor do Node sobe no domínio (a raiz costuma subir tudo).
  let {
    project,
    workspace,
    disabled = false,
    onuse,
  }: { project: Project; workspace: Workspace; disabled?: boolean; onuse: (command: string) => void } = $props();

  const icon: Record<PackageRole, GlyphName> = {
    frontend: "globe",
    backend: "server",
    app: "apps",
    library: "package",
  };
  const roleLabel = (r: PackageRole) =>
    ({ frontend: t("Front-end"), backend: t("Back-end"), app: t("Aplicação"), library: t("Biblioteca") })[r];

  const current = $derived(project.node_enabled ? project.node_command : null);
</script>

<p class="caption intro">
  {t("Escolha o que o servidor do Node sobe no domínio do projeto.")}
</p>

<ul class="packages">
  {#if workspace.root_command}
    {@const active = current === workspace.root_command}
    <li class:active>
      <Glyph name="layers" size={16} />
      <div class="text">
        <strong>{t("Projeto inteiro")}</strong>
        <span class="caption mono" title={workspace.root_command}>{workspace.root_command}</span>
      </div>
      {#if active}
        <span class="tag on"><Glyph name="check" size={12} />{t("No domínio")}</span>
      {:else}
        <button class="btn" {disabled} onclick={() => onuse(workspace.root_command!)}>{t("Usar")}</button>
      {/if}
    </li>
  {/if}

  {#each workspace.packages as p (p.dir)}
    {@const active = p.dev_command !== null && current === p.dev_command}
    <li class:active>
      <Glyph name={icon[p.role]} size={16} />
      <div class="text">
        <span class="name">
          <strong title={p.name}>{p.name}</strong>
          <span class="tag">{p.framework ?? roleLabel(p.role)}</span>
        </span>
        <span class="caption mono" title={p.dev_command ?? p.dir}>{p.dir}</span>
      </div>
      {#if active}
        <span class="tag on"><Glyph name="check" size={12} />{t("No domínio")}</span>
      {:else if p.dev_command}
        <button class="btn" {disabled} title={p.dev_command} onclick={() => onuse(p.dev_command!)}>{t("Usar")}</button>
      {:else}
        <span class="caption">{t("Sem servidor")}</span>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .intro {
    margin: 0 0 4px;
  }
  .packages {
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
    color: var(--text-2);
  }
  li.active {
    background: var(--accent-soft);
  }
  li.active :global(.glyph) {
    color: var(--accent-text);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    color: var(--text);
  }
  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  strong,
  .text .caption {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  strong {
    font-weight: 600;
  }
  .tag {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    line-height: 18px;
    padding: 0 6px;
    border-radius: 9px;
    font-weight: 600;
    background: var(--subtle-hover);
    color: var(--text-2);
  }
  .tag.on {
    background: var(--accent-soft);
    color: var(--accent-text);
  }
  li.active .tag.on {
    background: var(--card);
  }
</style>
