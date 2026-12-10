import { useState } from "react";
import type { DuplicateGroup, FileEntry } from "../types";
import { formatBytes, formatTime, softPath } from "../lib/format";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";

function statusBadge(file: FileEntry) {
  if (file.status === "missing") return <Badge tone="miss">暂不存在</Badge>;
  if (file.status === "unreadable") return <Badge tone="warn">无法读取</Badge>;
  if (file.dirty) return <Badge tone="warn">已变化</Badge>;
  return null;
}

function hardlinkNote(files: FileEntry[]) {
  const counts = new Map<string, number>();
  for (const file of files) {
    if (file.status === "ok" && file.hardlinkKey) {
      counts.set(file.hardlinkKey, (counts.get(file.hardlinkKey) ?? 0) + 1);
    }
  }
  return [...counts.values()].some((count) => count > 1);
}

export function GroupCard({
  group,
  selected,
  onSelect,
  onKeep,
  onKeepAll,
  disabled,
}: {
  group: DuplicateGroup;
  selected: string | undefined;
  onSelect: (path: string) => void;
  onKeep: () => void;
  onKeepAll: () => void;
  disabled: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const visible = expanded ? group.files : group.files.slice(0, 8);
  const hidden = group.files.length - visible.length;
  const allMissing = group.files.every((file) => file.status !== "ok");
  const linked = hardlinkNote(group.files);

  return (
    <article className="rounded-3xl border border-line bg-card px-4 py-4 shadow-[0_16px_40px_rgba(60,40,20,0.04)] sm:px-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <p className="font-mono text-[11px] tracking-wide text-muted">{group.md5}</p>
          <h3 className="mt-1 text-lg font-medium">{group.fileCount} 个完全相同的文件</h3>
          <p className="mt-1 text-sm text-muted">
            共 {formatBytes(group.totalBytes)}
            {group.reclaimableBytes > 0 ? ` · 只留一份大约可释放 ${formatBytes(group.reclaimableBytes)}` : ""}
          </p>
        </div>
        {group.hiddenResolved ? <Badge tone="good">已选择全部保留</Badge> : null}
      </header>

      <ul className="mt-4 divide-y divide-line/80">
        {visible.map((file) => {
          const canKeep = file.status === "ok" && !group.hiddenResolved;
          return (
            <li key={file.path}>
              <label className="flex cursor-pointer gap-3 py-3">
                <input
                  type="radio"
                  className="mt-1"
                  name={group.md5}
                  checked={selected === file.path}
                  disabled={!canKeep || disabled}
                  onChange={() => onSelect(file.path)}
                />
                <span className="min-w-0 flex-1">
                  <span className="flex flex-wrap items-center gap-2">
                    <span className="font-medium">{file.name}</span>
                    {statusBadge(file)}
                  </span>
                  <span className="mt-1 block break-words font-mono text-[12px] leading-5 text-muted">{softPath(file.path)}</span>
                  <span className="mt-1 block text-xs text-muted">
                    {formatBytes(file.size)} · {formatTime(file.mtimeMs)}
                  </span>
                </span>
              </label>
            </li>
          );
        })}
      </ul>

      {hidden > 0 ? (
        <button className="text-sm text-copper hover:underline" type="button" onClick={() => setExpanded(true)}>
          还有 {hidden} 个，展开
        </button>
      ) : null}

      {linked ? (
        <p className="mt-3 rounded-2xl bg-[#f8efe2] px-3 py-2 text-sm leading-6 text-amber">
          其中有硬链接，它们其实是同一份数据。去掉一个路径不会释放磁盘空间。
        </p>
      ) : null}

      {group.hiddenResolved ? null : (
        <footer className="mt-4 flex flex-col gap-2 sm:flex-row">
          <Button disabled={disabled || allMissing || !selected} onClick={onKeep}>
            {allMissing ? "没有可以保留的文件" : "保留所选，其余移入废纸篓"}
          </Button>
          <Button variant="outline" disabled={disabled} onClick={onKeepAll}>
            全部保留
          </Button>
        </footer>
      )}
    </article>
  );
}
