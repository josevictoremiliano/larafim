// Go e CLI do Laravel (instalar/remover) e situação do Rust.
import { invoke } from "@tauri-apps/api/core";
import { inTauri, mockEmit } from "./api";

export type ToolId = "go" | "laravel-cli";

export interface ToolRow {
  id: ToolId;
  label: string;
  installed: string | null;
  latest: string | null;
  update_available: boolean;
  installing: boolean;
  /** Outro igual no PATH, fora do Larafim. */
  on_path: string | null;
}

export interface ToolchainOverview {
  tools: ToolRow[];
  catalog_error: string | null;
  rust: { version: string | null; cpp_tools: boolean | null };
}

export interface ToolProgress {
  id: ToolId;
  received: number;
  total: number | null;
}

export interface ToolDone {
  id: ToolId;
  ok: boolean;
  error: string | null;
}

// ---------- Dados de exemplo (navegador) ----------
const mockRows: ToolRow[] = [
  { id: "go", label: "Go", installed: "1.27.4", latest: "1.27.5", update_available: true, installing: false, on_path: null },
  { id: "laravel-cli", label: "Laravel CLI", installed: null, latest: "0.5.5", update_available: false, installing: false, on_path: "C:\\Herd\\bin\\laravel.exe" },
];

const mock = {
  overview: async (_refresh = false): Promise<ToolchainOverview> => ({
    tools: mockRows.map((r) => ({ ...r })),
    catalog_error: null,
    rust: { version: "1.99.0", cpp_tools: false },
  }),
  install: async (id: ToolId) => {
    const row = mockRows.find((r) => r.id === id)!;
    let received = 0;
    const total = 79_000_000;
    const timer = setInterval(() => {
      received += 8_000_000;
      if (received < total) return mockEmit("toolchain:progress", { id, received, total });
      clearInterval(timer);
      Object.assign(row, { installed: row.latest, update_available: false });
      mockEmit("toolchain:done", { id, ok: true, error: null });
    }, 120);
  },
  cancel: async (_id: ToolId) => {},
  remove: async (id: ToolId) => void Object.assign(mockRows.find((r) => r.id === id)!, { installed: null, update_available: false }),
  help: async (_topic: "rust" | "cpp") => {},
};

export const toolchainApi = inTauri
  ? {
      overview: (refresh = false) => invoke<ToolchainOverview>("toolchain_overview", { refresh }),
      install: (id: ToolId) => invoke<void>("toolchain_install", { id }),
      cancel: (id: ToolId) => invoke<void>("toolchain_cancel", { id }),
      remove: (id: ToolId) => invoke<void>("toolchain_remove", { id }),
      help: (topic: "rust" | "cpp") => invoke<void>("toolchain_help", { topic }),
    }
  : mock;
