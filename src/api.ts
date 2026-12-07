import type {
  AddRootsResponse,
  Bootstrap,
  CleanReport,
  DuplicatePage,
  ForgetReport,
  JobStart,
  MissingPage,
  ProgressSnapshot,
  RemoveRootReport,
  ResolveReport,
} from "./types";
import { inTauri } from "./lib/utils";

async function parse<T>(response: Response): Promise<T> {
  const text = await response.text();
  let body: { error?: string } | null = null;
  try {
    body = text ? (JSON.parse(text) as { error?: string }) : null;
  } catch {
    body = null;
  }
  if (!response.ok) {
    throw new Error(body?.error || text || `请求失败（${response.status}）`);
  }
  return body as T;
}

async function invoke<T>(name: string, request?: object): Promise<T> {
  const { invoke: call } = await import("@tauri-apps/api/core");
  return call<T>(name, request ? { request } : {});
}

async function getJson<T>(path: string): Promise<T> {
  return parse<T>(await fetch(path, { cache: "no-store" }));
}

async function postJson<T>(path: string, request: object): Promise<T> {
  return parse<T>(
    await fetch(path, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(request),
      cache: "no-store",
    }),
  );
}

function queryString(params: Record<string, string | number | boolean | undefined>) {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === "") continue;
    search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : "";
}

export async function pickDirectories(): Promise<string[] | null> {
  if (!inTauri()) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const selected = await open({
    directory: true,
    multiple: true,
    title: "选择要检查的文件夹",
  });
  if (!selected) return [];
  return Array.isArray(selected) ? selected : [selected];
}

export const api = {
  bootstrap: () => (inTauri() ? invoke<Bootstrap>("bootstrap") : getJson<Bootstrap>("/api/bootstrap")),
  progress: () => (inTauri() ? invoke<ProgressSnapshot>("progress") : getJson<ProgressSnapshot>("/api/progress")),
  duplicates: (input: { offset: number; limit: number; query?: string; includeResolved?: boolean }) => {
    const request = {
      offset: input.offset,
      limit: input.limit,
      query: input.query ?? "",
      includeResolved: input.includeResolved ?? false,
    };
    return inTauri()
      ? invoke<DuplicatePage>("duplicates", request)
      : getJson<DuplicatePage>(`/api/duplicates${queryString(request)}`);
  },
  missing: (input: { offset: number; limit: number; query?: string }) => {
    const request = { offset: input.offset, limit: input.limit, query: input.query ?? "" };
    return inTauri()
      ? invoke<MissingPage>("missing", request)
      : getJson<MissingPage>(`/api/missing${queryString(request)}`);
  },
  addRoots: (paths: string[]) =>
    inTauri() ? invoke<AddRootsResponse>("add_roots", { paths }) : postJson<AddRootsResponse>("/api/roots", { paths }),
  removeRoot: (path: string) =>
    inTauri()
      ? invoke<RemoveRootReport>("remove_root", { path })
      : postJson<RemoveRootReport>("/api/roots/remove", { path }),
  startScan: (roots: string[], force: boolean) =>
    inTauri()
      ? invoke<JobStart>("start_scan", { roots, force })
      : postJson<JobStart>("/api/scan", { roots, force }),
  startRefresh: (force: boolean) =>
    inTauri()
      ? invoke<JobStart>("start_refresh", { force })
      : postJson<JobStart>("/api/refresh", { force }),
  cancel: () =>
    inTauri() ? invoke<{ cancelled: boolean }>("cancel_job") : postJson<{ cancelled: boolean }>("/api/cancel", {}),
  resolve: (input: { md5: string; keepAll: boolean; keepPath?: string }) =>
    inTauri()
      ? invoke<ResolveReport>("resolve_group", input)
      : postJson<ResolveReport>("/api/resolve", input),
  clean: (mode: "missing" | "all") =>
    inTauri() ? invoke<CleanReport>("clean_records", { mode }) : postJson<CleanReport>("/api/clean", { mode }),
  dropRecords: (paths: string[]) =>
    inTauri()
      ? invoke<CleanReport>("drop_records", { paths })
      : postJson<CleanReport>("/api/records/drop", { paths }),
  forgetAll: () =>
    inTauri()
      ? invoke<ForgetReport>("forget_resolutions", { all: true })
      : postJson<ForgetReport>("/api/resolutions/forget", { all: true }),
};
