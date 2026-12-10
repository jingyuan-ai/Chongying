export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ["KB", "MB", "GB", "TB", "PB"];
  let value = bytes / 1024;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[index]}`;
}

export function formatTime(ms: number): string {
  if (!ms) return "时间未知";
  try {
    return new Intl.DateTimeFormat("zh-CN", {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date(ms));
  } catch {
    return "时间未知";
  }
}

export function formatSpeed(bytes: number, elapsedMs: number): string {
  if (elapsedMs < 400 || bytes <= 0) return "正在统计速度";
  return `${formatBytes(bytes / (elapsedMs / 1000))}/秒`;
}

export function baseName(path: string): string {
  const parts = path.split(/[/\\]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function softPath(path: string): string {
  return path.replaceAll("/", "/\u200b");
}

export function summarize(progress: {
  phase: string;
  error: string | null;
  lastReport: {
    cancelled: boolean;
    filesSeen: number;
    filesHashed: number;
    filesSkipped: number;
    filesMissing: number;
    warningCount: number;
  } | null;
}): string {
  if (progress.error) return progress.error;
  const report = progress.lastReport;
  if (!report) return progress.phase;
  if (report.cancelled) {
    return `已取消。这次新计算了 ${report.filesHashed} 个文件，已经写入的记录会保留。`;
  }
  const warning =
    report.warningCount > 0 ? `有 ${report.warningCount} 个路径没能读完。` : "";
  return `完成。看到 ${report.filesSeen} 个文件，新计算 ${report.filesHashed} 个，跳过 ${report.filesSkipped} 个没变化的。${
    report.filesMissing > 0 ? `另外 ${report.filesMissing} 个暂不存在。` : ""
  }${warning}`;
}
