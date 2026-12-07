import { FolderPlus, HardDrive, RefreshCw, Search, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, pickDirectories } from "./api";
import { GroupCard } from "./components/GroupCard";
import { Badge } from "./components/ui/badge";
import { Button } from "./components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "./components/ui/dialog";
import { Input, Textarea } from "./components/ui/input";
import { baseName, formatBytes, formatSpeed, formatTime, softPath, summarize } from "./lib/format";
import { inTauri } from "./lib/utils";
import type { Bootstrap, DuplicateGroup, DuplicatePage, MissingPage, ProgressSnapshot } from "./types";

const PAGE = 20;

type DialogState =
  | { type: "none" }
  | { type: "add" }
  | { type: "clean" }
  | { type: "remove-root"; path: string }
  | { type: "keep"; group: DuplicateGroup }
  | { type: "keep-all"; group: DuplicateGroup }
  | { type: "forget" };

function messageOf(error: unknown) {
  return error instanceof Error ? error.message : "出了点问题";
}

function linesOf(text: string) {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

export default function App() {
  const [boot, setBoot] = useState<Bootstrap | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [duplicates, setDuplicates] = useState<DuplicatePage | null>(null);
  const [missing, setMissing] = useState<MissingPage | null>(null);
  const [progress, setProgress] = useState<ProgressSnapshot | null>(null);
  const [tab, setTab] = useState<"dups" | "missing">("dups");
  const [page, setPage] = useState(0);
  const [search, setSearch] = useState("");
  const [query, setQuery] = useState("");
  const [force, setForce] = useState(false);
  const [listVersion, setListVersion] = useState(0);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState<Record<string, string>>({});
  const [dialog, setDialog] = useState<DialogState>({ type: "none" });
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [addText, setAddText] = useState("");
  const [cleanMode, setCleanMode] = useState<"missing" | "all">("missing");
  const [notice, setNotice] = useState<string | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);
  const baselineJob = useRef<number | null>(null);
  const sawRunning = useRef(false);
  const announcedJob = useRef(0);
  const forceRef = useRef(false);
  const addRef = useRef<(paths: string[]) => Promise<void>>(async () => {});
  forceRef.current = force;

  useEffect(() => {
    if (inTauri() && /Mac/.test(navigator.userAgent)) {
      document.documentElement.classList.add("mac-app");
    }
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setQuery(search.trim());
      setPage(0);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [search]);

  useEffect(() => {
    let cancel = false;
    setLoading(true);
    api
      .bootstrap()
      .then((value) => {
        if (!cancel) {
          setBoot(value);
          setBootError(null);
        }
      })
      .catch((error: unknown) => {
        if (!cancel) setBootError(messageOf(error));
      });
    api
      .duplicates({ offset: page * PAGE, limit: PAGE, query })
      .then((value) => {
        if (!cancel) setDuplicates(value);
      })
      .catch((error: unknown) => {
        if (!cancel) setNotice(messageOf(error));
      })
      .finally(() => {
        if (!cancel) setLoading(false);
      });
    return () => {
      cancel = true;
    };
  }, [listVersion, page, query]);

  useEffect(() => {
    if (tab !== "missing") return;
    let cancel = false;
    api
      .missing({ offset: 0, limit: 200, query })
      .then((value) => {
        if (!cancel) setMissing(value);
      })
      .catch((error: unknown) => {
        if (!cancel) setNotice(messageOf(error));
      });
    return () => {
      cancel = true;
    };
  }, [tab, query, listVersion]);

  useEffect(() => {
    if (!duplicates) return;
    setSelected((prev) => {
      const next = { ...prev };
      for (const group of duplicates.groups) {
        const current = next[group.md5];
        if (group.files.some((file) => file.path === current && file.status === "ok")) continue;
        const choices = group.files.filter((file) => file.status === "ok");
        if (choices.length === 0) {
          delete next[group.md5];
          continue;
        }
        next[group.md5] = choices.reduce((best, file) => (file.mtimeMs < best.mtimeMs ? file : best)).path;
      }
      return next;
    });
  }, [duplicates]);

  useEffect(() => {
    let stop = false;
    let timer = 0;
    const loop = async () => {
      if (stop) return;
      try {
        const next = await api.progress();
        if (stop) return;
        setProgress(next);
        if (next.running) sawRunning.current = true;
        const finishedNewJob =
          !next.running &&
          next.jobId > 0 &&
          next.jobId !== announcedJob.current &&
          (sawRunning.current || next.jobId !== baselineJob.current);
        if (baselineJob.current === null) {
          baselineJob.current = next.jobId;
        } else if (finishedNewJob) {
          announcedJob.current = next.jobId;
          sawRunning.current = false;
          setNotice(summarize(next));
          setWarnings(next.lastReport?.warnings ?? []);
          setListVersion((value) => value + 1);
        }
      } catch {
        // 进度读失败时，列表请求会把错误显示出来。
      }
      timer = window.setTimeout(() => void loop(), 600);
    };
    void loop();
    return () => {
      stop = true;
      window.clearTimeout(timer);
    };
  }, []);

  async function addPaths(paths: string[]) {
    const unique = [...new Set(paths.map((path) => path.trim()).filter(Boolean))];
    if (unique.length === 0) {
      setDialogError("先写上至少一个文件夹的绝对路径");
      return;
    }
    setBusy(true);
    setDialogError(null);
    try {
      const added = await api.addRoots(unique);
      const notes = [...added.errors, ...added.notices];
      if (added.added.length > 0) {
        await api.startScan(
          added.added.map((root) => root.path),
          forceRef.current,
        );
      }
      setDialog({ type: "none" });
      setAddText("");
      if (notes.length > 0) {
        setNotice(notes.map((item) => `${item.path}：${item.message}`).join("\n"));
        setWarnings([]);
      } else if (added.added.length === 0) {
        setNotice("没有新的文件夹被加入");
      }
      setListVersion((value) => value + 1);
    } catch (error) {
      setDialogError(messageOf(error));
      setNotice(messageOf(error));
    } finally {
      setBusy(false);
    }
  }
  addRef.current = addPaths;

  useEffect(() => {
    if (!inTauri()) return;
    let unlisten: (() => void) | undefined;
    let stop = false;
    void (async () => {
      const { getCurrentWebview } = await import("@tauri-apps/api/webview");
      const dispose = await getCurrentWebview().onDragDropEvent((event) => {
        if (event.payload.type === "drop") {
          void addRef.current(event.payload.paths);
        }
      });
      if (stop) dispose();
      else unlisten = dispose;
    })();
    return () => {
      stop = true;
      unlisten?.();
    };
  }, []);

  async function openAdd() {
    setDialogError(null);
    const picked = await pickDirectories();
    if (picked && picked.length === 0) return;
    setAddText(picked?.join("\n") ?? "");
    setDialog({ type: "add" });
  }

  async function refreshList() {
    setBusy(true);
    try {
      await api.startRefresh(force);
    } catch (error) {
      setNotice(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function updateRoot(path: string) {
    setBusy(true);
    try {
      await api.startScan([path], force);
    } catch (error) {
      setNotice(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function confirmRemoveRoot(path: string) {
    setBusy(true);
    setDialogError(null);
    try {
      const report = await api.removeRoot(path);
      setDialog({ type: "none" });
      setNotice(`已停止跟踪这个文件夹，清掉了 ${report.removedFiles} 条记录。磁盘上的文件还在。`);
      setWarnings([]);
      setListVersion((value) => value + 1);
    } catch (error) {
      setDialogError(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function confirmClean() {
    setBusy(true);
    setDialogError(null);
    try {
      const report = await api.clean(cleanMode);
      setDialog({ type: "none" });
      setNotice(
        cleanMode === "all"
          ? `已清空计算记录，共 ${report.removedFiles} 个文件。磁盘上的文件没有删除。`
          : `已清理 ${report.removedFiles} 条暂不存在的记录。`,
      );
      setWarnings([]);
      setListVersion((value) => value + 1);
    } catch (error) {
      setDialogError(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function confirmKeep(group: DuplicateGroup) {
    const keepPath = selected[group.md5];
    if (!keepPath) return;
    setBusy(true);
    setDialogError(null);
    try {
      const report = await api.resolve({ md5: group.md5, keepAll: false, keepPath });
      setListVersion((value) => value + 1);
      if (report.errors.length > 0) {
        setDialogError(report.errors.map((item) => `${item.path}：${item.message}`).join("\n"));
        return;
      }
      setDialog({ type: "none" });
      setNotice(
        `已保留 1 份。${report.trashed.length} 个文件移到了废纸篓，${report.removedRecords.length - report.trashed.length} 条已经不在的记录被清掉。`,
      );
      setWarnings(report.hardlinkNotes);
    } catch (error) {
      setDialogError(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function confirmKeepAll(group: DuplicateGroup) {
    setBusy(true);
    setDialogError(null);
    try {
      await api.resolve({ md5: group.md5, keepAll: true });
      setDialog({ type: "none" });
      setNotice("这组文件全部保留，已经从重复列表里拿掉。以后如果又出现新的相同文件，会重新列出来。");
      setWarnings([]);
      setListVersion((value) => value + 1);
    } catch (error) {
      setDialogError(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function confirmForget() {
    setBusy(true);
    setDialogError(null);
    try {
      const report = await api.forgetAll();
      setDialog({ type: "none" });
      setNotice(`已撤销 ${report.removed} 组「全部保留」。它们会重新出现在列表里。`);
      setWarnings([]);
      setListVersion((value) => value + 1);
    } catch (error) {
      setDialogError(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  async function dropMissing(paths: string[]) {
    setBusy(true);
    try {
      const report = await api.dropRecords(paths);
      const extra = report.errors.length ? report.errors.map((item) => item.message).join(" ") : "";
      setNotice(`移除了 ${report.removedFiles} 条记录。${extra}`);
      setWarnings([]);
      setListVersion((value) => value + 1);
    } catch (error) {
      setNotice(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  if (!boot && bootError) {
    return (
      <main className="grid min-h-screen place-items-center px-6">
        <div className="max-w-md text-center">
          <h1 className="font-serif text-4xl">重影还没连上</h1>
          <p className="mt-3 text-sm leading-6 text-muted">{bootError}</p>
          <Button className="mt-6" onClick={() => setListVersion((value) => value + 1)}>
            重试
          </Button>
        </div>
      </main>
    );
  }

  if (!boot) {
    return (
      <main className="grid min-h-screen place-items-center text-muted">正在打开这台电脑上的记录…</main>
    );
  }

  const running = Boolean(progress?.running);
  const pageCount = Math.max(1, Math.ceil((duplicates?.totalGroups ?? 0) / PAGE));
  const percent =
    progress && progress.filesTotal > 0
      ? Math.min(100, Math.round((progress.filesHashed / progress.filesTotal) * 100))
      : null;

  return (
    <div className="md:grid md:min-h-screen md:grid-cols-[320px_minmax(0,1fr)]">
      <aside className="rail-pad bg-rail px-5 py-6 text-cream md:sticky md:top-0 md:h-screen md:overflow-y-auto">
        <div className="flex items-center gap-3">
          <span className="grid h-10 w-10 place-items-center rounded-2xl bg-copper font-serif text-lg text-white">重</span>
          <div>
            <div className="font-serif text-[28px] leading-none">重影</div>
            <div className="mt-1 text-xs tracking-[0.16em] text-cream/55">CHONGYING</div>
          </div>
        </div>
        <p className="mt-5 text-sm leading-6 text-cream/75">找出完全相同的文件，决定留下哪一份。</p>
        <Button className="mt-5 w-full" onClick={() => void openAdd()} disabled={running || busy}>
          <FolderPlus className="h-4 w-4" />
          添加目录
        </Button>
        <label className="mt-3 flex items-center gap-2 text-xs text-cream/70">
          <input type="checkbox" checked={force} onChange={(event) => setForce(event.target.checked)} />
          更新时忽略缓存，全部重算
        </label>

        <div className="mt-8 text-xs tracking-[0.14em] text-cream/45">文件夹</div>
        <div className="mt-3 space-y-3">
          {boot.roots.length === 0 ? (
            <p className="text-sm leading-6 text-cream/60">还没有目录。可以一次添加多个。</p>
          ) : (
            boot.roots.map((root) => (
              <div key={root.path} className="rounded-2xl bg-white/6 px-3 py-3">
                <div className="flex items-start justify-between gap-2">
                  <p className="break-all text-sm leading-5" title={root.path}>
                    {baseName(root.path)}
                  </p>
                  {root.exists ? null : <Badge tone="miss">暂不存在</Badge>}
                </div>
                <p className="mt-1 break-words font-mono text-[11px] leading-4 text-cream/45">{softPath(root.path)}</p>
                <p className="mt-2 text-xs text-cream/60">
                  {root.fileCount} 个文件
                  {root.missingCount > 0 ? ` · ${root.missingCount} 个暂不存在` : ""}
                  {root.lastScannedAtMs ? ` · ${formatTime(root.lastScannedAtMs)}` : " · 还没计算"}
                </p>
                <div className="mt-3 flex gap-2">
                  <Button
                    size="sm"
                    variant="quiet"
                    disabled={running || busy}
                    onClick={() => void updateRoot(root.path)}
                  >
                    更新
                  </Button>
                  <Button
                    size="sm"
                    variant="quiet"
                    disabled={running || busy}
                    onClick={() => {
                      setDialogError(null);
                      setDialog({ type: "remove-root", path: root.path });
                    }}
                  >
                    移除
                  </Button>
                </div>
              </div>
            ))
          )}
        </div>

        <div className="mt-8 space-y-1 text-sm text-cream/70">
          <p>已记录 {boot.stats.fileCount} 个文件</p>
          <p>计算时使用 {boot.stats.cpuCount} 个线程</p>
          <p className="break-words font-mono text-[11px] leading-4 text-cream/40" title={boot.stats.dbPath}>
            {softPath(boot.stats.dbPath)}
          </p>
        </div>
        <Button
          className="mt-5"
          variant="quiet"
          disabled={running || busy}
          onClick={() => {
            setDialogError(null);
            setDialog({ type: "clean" });
          }}
        >
          <Trash2 className="h-4 w-4" />
          清理记录
        </Button>
        <p className="mt-6 text-xs leading-5 text-cream/40">记录只留在这台电脑上，不会上传。</p>
      </aside>

      <main className="min-w-0 px-4 py-6 sm:px-8">
        <div className="flex flex-col gap-4 lg:flex-row lg:items-end lg:justify-between">
          <div>
            <div className="flex gap-2">
              <button
                type="button"
                className={`rounded-full px-3 py-1 text-sm ${tab === "dups" ? "bg-ink text-cream" : "text-muted"}`}
                onClick={() => setTab("dups")}
              >
                重复文件
              </button>
              <button
                type="button"
                className={`rounded-full px-3 py-1 text-sm ${tab === "missing" ? "bg-ink text-cream" : "text-muted"}`}
                onClick={() => setTab("missing")}
              >
                暂不存在
              </button>
            </div>
            <h1 className="mt-3 font-serif text-4xl">
              {tab === "dups" ? `${duplicates?.actionableGroups ?? 0} 组重复` : `${missing?.total ?? boot.stats.missingCount} 个暂不存在`}
            </h1>
            <p className="mt-2 text-sm text-muted">
              {tab === "dups"
                ? `可释放约 ${formatBytes(duplicates?.reclaimableBytes ?? 0)}。只出现过一次的文件不会列在这里。`
                : "这些路径已经不在磁盘上，记录还留着。清理不会影响还在的文件。"}
            </p>
          </div>
          <div className="flex flex-col gap-2 sm:flex-row">
            <div className="relative">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-muted" />
              <Input
                className="w-full pl-9 sm:w-72"
                placeholder="搜索文件名、路径或 MD5"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>
            <Button variant="outline" disabled={running || busy} onClick={() => void refreshList()}>
              <RefreshCw className={`h-4 w-4 ${running ? "animate-spin" : ""}`} />
              刷新列表
            </Button>
          </div>
        </div>

        {running && progress ? (
          <section className="mt-5 rounded-3xl border border-line bg-card px-4 py-4">
            <div className="flex items-center justify-between gap-3">
              <p className="text-sm">
                {progress.phase}
                {progress.filesTotal > 0
                  ? ` · ${progress.filesHashed} / ${progress.filesTotal}`
                  : progress.filesSeen > 0
                    ? ` · 已发现 ${progress.filesSeen} 个文件`
                    : ""}
                {progress.filesSkipped > 0 ? ` · 跳过 ${progress.filesSkipped} 个未变化` : ""}
              </p>
              <Button size="sm" variant="ghost" onClick={() => void api.cancel()}>
                取消
              </Button>
            </div>
            <div className={`mt-3 h-1.5 rounded-full bg-paper ${percent === null ? "indeterminate" : ""}`}>
              {percent === null ? (
                <span />
              ) : (
                <div className="h-full rounded-full bg-copper" style={{ width: `${percent}%` }} />
              )}
            </div>
            <p className="mt-2 truncate text-xs text-muted" title={progress.currentPath}>
              {formatSpeed(progress.bytesHashed, progress.elapsedMs)}
              {progress.currentPath ? ` · ${progress.currentPath}` : ""}
            </p>
          </section>
        ) : null}

        {notice ? (
          <section className="mt-4 rounded-3xl border border-line bg-[#fff7ee] px-4 py-3 text-sm leading-6">
            <div className="flex items-start justify-between gap-3">
              <p className="whitespace-pre-wrap">{notice}</p>
              <button type="button" className="text-muted" onClick={() => setNotice(null)} aria-label="关闭提示">
                关闭
              </button>
            </div>
            {warnings.length > 0 ? (
              <ul className="mt-2 max-h-32 space-y-1 overflow-auto font-mono text-[11px] text-muted">
                {warnings.slice(0, 8).map((warning) => (
                  <li key={warning}>{warning}</li>
                ))}
              </ul>
            ) : null}
          </section>
        ) : null}

        {(duplicates?.hiddenResolved ?? 0) > 0 && tab === "dups" ? (
          <div className="mt-4">
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                setDialogError(null);
                setDialog({ type: "forget" });
              }}
            >
              已全部保留 {duplicates?.hiddenResolved} 组，点此重新列出
            </Button>
          </div>
        ) : null}

        {tab === "dups" ? (
          <section className="mt-5 space-y-4">
            {loading && !duplicates ? <p className="text-sm text-muted">正在整理重复列表…</p> : null}
            {duplicates && duplicates.groups.length === 0 ? (
              <EmptyState scanned={boot.roots.some((root) => root.lastScannedAtMs)} />
            ) : null}
            {duplicates?.groups.map((group) => (
              <GroupCard
                key={group.md5}
                group={group}
                selected={selected[group.md5]}
                disabled={running || busy}
                onSelect={(path) => setSelected((prev) => ({ ...prev, [group.md5]: path }))}
                onKeep={() => {
                  setDialogError(null);
                  setDialog({ type: "keep", group });
                }}
                onKeepAll={() => {
                  setDialogError(null);
                  setDialog({ type: "keep-all", group });
                }}
              />
            ))}
            {(duplicates?.totalGroups ?? 0) > PAGE ? (
              <div className="flex items-center justify-between text-sm">
                <Button variant="outline" size="sm" disabled={page === 0} onClick={() => setPage((value) => value - 1)}>
                  上一页
                </Button>
                <span className="text-muted">
                  第 {page + 1} / {pageCount} 页
                </span>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={page + 1 >= pageCount}
                  onClick={() => setPage((value) => value + 1)}
                >
                  下一页
                </Button>
              </div>
            ) : null}
          </section>
        ) : (
          <section className="mt-5">
            {!missing ? <p className="text-sm text-muted">正在核对哪些路径已经不在…</p> : null}
            {missing && missing.files.length === 0 ? (
              <div className="rounded-3xl border border-dashed border-line bg-card px-6 py-12 text-center">
                <HardDrive className="mx-auto h-8 w-8 text-muted" />
                <p className="mt-3 text-sm text-muted">没有暂不存在的记录。</p>
              </div>
            ) : null}
            <ul className="space-y-3">
              {missing?.files.map((file) => (
                <li key={file.path} className="rounded-3xl border border-line bg-card px-4 py-4">
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <p className="font-medium">{file.name}</p>
                        <Badge tone="miss">暂不存在</Badge>
                      </div>
                      <p className="mt-1 break-words font-mono text-[12px] text-muted">{softPath(file.path)}</p>
                      <p className="mt-1 text-xs text-muted">
                        MD5 {file.md5} · {formatBytes(file.size)}
                      </p>
                    </div>
                    <Button size="sm" variant="outline" disabled={busy || running} onClick={() => void dropMissing([file.path])}>
                      移除记录
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
            {missing && missing.total > missing.files.length ? (
              <p className="mt-3 text-sm text-muted">还有 {missing.total - missing.files.length} 条，用搜索缩小范围。</p>
            ) : null}
            {missing && missing.unreadableCount > 0 ? (
              <p className="mt-3 text-sm text-muted">另有 {missing.unreadableCount} 个文件无法读取。刷新列表可以再试一次。</p>
            ) : null}
          </section>
        )}
      </main>

      <Dialog open={dialog.type !== "none"} onOpenChange={(open) => !open && setDialog({ type: "none" })}>
        <DialogContent>
          {dialog.type === "add" ? (
            <>
              <DialogTitle>添加文件夹</DialogTitle>
              <DialogDescription>
                {inTauri()
                  ? "可以选择多个文件夹，也可以每行粘贴一个绝对路径。添加后会立刻开始计算。"
                  : "每行一个绝对路径。浏览器里的开发界面不能弹出系统文件夹窗口，安装后的 Mac 应用可以。"}
              </DialogDescription>
              <Textarea
                className="mt-4 font-mono"
                value={addText}
                onChange={(event) => setAddText(event.target.value)}
                placeholder={"/Users/你的名字/Pictures\n/Users/你的名字/Downloads"}
              />
              {dialogError ? <p className="mt-3 whitespace-pre-wrap text-sm text-[#8f2d1f]">{dialogError}</p> : null}
              <div className="mt-5 flex justify-end gap-2">
                <Button variant="ghost" onClick={() => setDialog({ type: "none" })}>
                  取消
                </Button>
                <Button disabled={busy} onClick={() => void addPaths(linesOf(addText))}>
                  开始计算
                </Button>
              </div>
            </>
          ) : null}

          {dialog.type === "clean" ? (
            <>
              <DialogTitle>清理记录</DialogTitle>
              <DialogDescription>清理只影响本地数据库，不会删除还在磁盘上的文件。</DialogDescription>
              <div className="mt-4 space-y-3 text-sm">
                <label className="flex gap-2">
                  <input
                    type="radio"
                    checked={cleanMode === "missing"}
                    onChange={() => setCleanMode("missing")}
                  />
                  只清理「暂不存在」的记录
                </label>
                <label className="flex gap-2">
                  <input type="radio" checked={cleanMode === "all"} onChange={() => setCleanMode("all")} />
                  清空全部计算记录，包括文件夹列表
                </label>
              </div>
              {dialogError ? <p className="mt-3 text-sm text-[#8f2d1f]">{dialogError}</p> : null}
              <div className="mt-5 flex justify-end gap-2">
                <Button variant="ghost" onClick={() => setDialog({ type: "none" })}>
                  取消
                </Button>
                <Button variant="danger" disabled={busy} onClick={() => void confirmClean()}>
                  清理
                </Button>
              </div>
            </>
          ) : null}

          {dialog.type === "remove-root" ? (
            <>
              <DialogTitle>移除这个文件夹？</DialogTitle>
              <DialogDescription>
                不再跟踪「{dialog.path}」，并删掉只属于它的计算记录。磁盘上的文件不会被删除。
              </DialogDescription>
              {dialogError ? <p className="mt-3 text-sm text-[#8f2d1f]">{dialogError}</p> : null}
              <div className="mt-5 flex justify-end gap-2">
                <Button variant="ghost" onClick={() => setDialog({ type: "none" })}>
                  取消
                </Button>
                <Button variant="danger" disabled={busy} onClick={() => void confirmRemoveRoot(dialog.path)}>
                  移除记录
                </Button>
              </div>
            </>
          ) : null}

          {dialog.type === "keep" ? (
            <KeepDialog
              group={dialog.group}
              keepPath={selected[dialog.group.md5]}
              busy={busy}
              error={dialogError}
              onCancel={() => setDialog({ type: "none" })}
              onConfirm={() => void confirmKeep(dialog.group)}
            />
          ) : null}

          {dialog.type === "keep-all" ? (
            <>
              <DialogTitle>这些文件全部保留？</DialogTitle>
              <DialogDescription>
                {dialog.group.fileCount} 个文件都会留在原处，并且从重复列表里消失。之后如果又出现新的相同文件，会重新列出来。
              </DialogDescription>
              {dialogError ? <p className="mt-3 text-sm text-[#8f2d1f]">{dialogError}</p> : null}
              <div className="mt-5 flex justify-end gap-2">
                <Button variant="ghost" onClick={() => setDialog({ type: "none" })}>
                  取消
                </Button>
                <Button disabled={busy} onClick={() => void confirmKeepAll(dialog.group)}>
                  全部保留
                </Button>
              </div>
            </>
          ) : null}

          {dialog.type === "forget" ? (
            <>
              <DialogTitle>重新列出已经全部保留的组？</DialogTitle>
              <DialogDescription>这只会撤销之前的「全部保留」，不会删除任何文件。</DialogDescription>
              {dialogError ? <p className="mt-3 text-sm text-[#8f2d1f]">{dialogError}</p> : null}
              <div className="mt-5 flex justify-end gap-2">
                <Button variant="ghost" onClick={() => setDialog({ type: "none" })}>
                  取消
                </Button>
                <Button disabled={busy} onClick={() => void confirmForget()}>
                  重新列出
                </Button>
              </div>
            </>
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

function EmptyState({ scanned }: { scanned: boolean }) {
  return (
    <div className="rounded-3xl border border-dashed border-line bg-card px-6 py-14 text-center">
      <p className="font-serif text-3xl">{scanned ? "没有重复文件" : "从文件夹开始"}</p>
      <p className="mx-auto mt-3 max-w-md text-sm leading-6 text-muted">
        {scanned
          ? "已经记录的文件都只出现了一次，所以不在这里列出。处理过、并选择全部保留的组也不会再出现。"
          : "添加一个或多个文件夹后，重影会算出每个文件的文件名、绝对路径和 MD5，再把完全相同的列出来。"}
      </p>
    </div>
  );
}

function KeepDialog({
  group,
  keepPath,
  busy,
  error,
  onCancel,
  onConfirm,
}: {
  group: DuplicateGroup;
  keepPath: string | undefined;
  busy: boolean;
  error: string | null;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const kept = group.files.find((file) => file.path === keepPath);
  const trashed = group.files.filter((file) => file.path !== keepPath && file.status === "ok");
  const ghosts = group.files.filter((file) => file.path !== keepPath && file.status !== "ok");
  return (
    <>
      <DialogTitle>保留这一份？</DialogTitle>
      <DialogDescription>
        将保留「{kept?.name ?? "所选文件"}」。其余还在磁盘上的文件会移到废纸篓，之后还能从废纸篓找回。
      </DialogDescription>
      <ul className="mt-4 max-h-48 space-y-2 overflow-auto text-sm">
        {trashed.slice(0, 8).map((file) => (
          <li key={file.path} className="break-all font-mono text-[12px] text-muted">
            移走 {file.path}
          </li>
        ))}
        {trashed.length > 8 ? <li className="text-muted">另有 {trashed.length - 8} 个</li> : null}
        {ghosts.length > 0 ? <li className="text-muted">{ghosts.length} 条暂不存在的记录会被清掉</li> : null}
      </ul>
      {error ? <p className="mt-3 whitespace-pre-wrap text-sm text-[#8f2d1f]">{error}</p> : null}
      <div className="mt-5 flex justify-end gap-2">
        <Button variant="ghost" onClick={onCancel}>
          取消
        </Button>
        <Button variant="danger" disabled={busy || !keepPath} onClick={onConfirm}>
          {trashed.length > 0 ? "移到废纸篓" : "清除其余记录"}
        </Button>
      </div>
    </>
  );
}
