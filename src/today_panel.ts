// Today（今日）— 姚总 2026-12-24 指示加入并并入新版本。
// 单一数据源 = Rust 后端 dispatch_get_board（与调度台同一 SQLite），
// 只汇总真实任务/审批/日报，不编造；无数据如实显示 0 与空状态。
import { invoke } from "@tauri-apps/api/core";
import { escapeHtml, tHtml } from "./i18n";

interface Worker { id: string; name: string; color: string }
interface BTask {
  id: string; title: string; workerId: string | null; status: string;
  progress: number; result: string; priority: string;
  createdAt: number; updatedAt: number;
}
interface Approval { id: string; title: string; status: string }
interface Report { id: string; workerId: string; date: string; completion: string; blockers: string }
interface Board {
  workers: Worker[]; tasks: BTask[]; approvals: Approval[];
  dailyReports: Report[]; notifications: Array<{ status: string }>;
  events: Array<{ createdAt: number }>;
}

const STATUS_LABEL: Record<string, string> = {
  queued: "待派发", running: "进行中", review: "待验收",
  blocked: "阻塞", done: "已完成", stopped: "已停止",
};

let board: Board | null = null;
let boardError = "";
let loading = false;

export async function loadTodayBoard(rerender: () => void): Promise<void> {
  if (loading) return;
  loading = true;
  try {
    board = await Promise.race([
      invoke<Board>("dispatch_get_board"),
      new Promise<never>((_, rej) => setTimeout(() => rej(new Error("Today 加载超时，请关闭后重试")), 15000)),
    ]);
    boardError = "";
  } catch (e) {
    boardError = String(e);
  } finally {
    loading = false;
    rerender();
  }
}

function startOfToday(): number {
  const d = new Date();
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}
function todayKey(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

export function renderTodayPanel(): string {
  const head = `<div class="dp-head"><div>
      <div class="modal-title">Today · ${tHtml("今日")}</div>
      <div class="modal-desc">${escapeHtml(todayKey())} · ${tHtml("今日任务 / 阻塞 / 待验收 / 日报，与调度台同一真实数据")}</div>
    </div><div class="dp-head-actions">
      <button id="today-refresh-btn" class="btn" type="button">${tHtml("刷新")}</button>
      <button id="today-open-dispatch-btn" class="btn" type="button">${tHtml("打开调度台")}</button>
      <button id="modal-cancel-btn" class="btn primary" type="button">${tHtml("关闭")}</button>
    </div></div>`;
  if (boardError) {
    return `${head}<div class="modal-hint">${tHtml("后端不可用：{0}（Today 数据源为调度台后端，未降级为模拟数据）", escapeHtml(boardError))}</div>`;
  }
  if (!board) return `${head}<div class="modal-hint">${tHtml("加载中…")}</div>`;

  const b = board;
  const since = startOfToday();
  const workerById = new Map(b.workers.map((w) => [w.id, w]));
  const touchedToday = b.tasks.filter((x) => x.updatedAt >= since || x.createdAt >= since);
  const count = (st: string) => b.tasks.filter((x) => x.status === st).length;
  const doneToday = touchedToday.filter((x) => x.status === "done").length;
  const pendingApprovals = b.approvals.filter((a) => a.status.startsWith("pending")).length;
  const reportsToday = b.dailyReports.filter((r) => r.date === todayKey());
  const focus = [...b.tasks]
    .filter((x) => ["blocked", "review", "running", "queued"].includes(x.status))
    .sort((a, c) => {
      const rank = (s: string) => ({ blocked: 0, review: 1, running: 2, queued: 3 } as Record<string, number>)[s] ?? 4;
      return rank(a.status) - rank(c.status) || c.updatedAt - a.updatedAt;
    })
    .slice(0, 30);

  const metric = (label: string, value: number) =>
    `<div class="dp-metric"><span>${tHtml(label)}</span><strong>${value}</strong></div>`;

  return `${head}
    <div class="dp-metrics">
      ${metric("今日有更新", touchedToday.length)}
      ${metric("进行中", count("running"))}
      ${metric("待验收", count("review"))}
      ${metric("阻塞", count("blocked"))}
      ${metric("今日已完成", doneToday)}
      ${metric("待拍板审批", pendingApprovals)}
    </div>
    <div class="account-section-title">${tHtml("今日重点（阻塞优先）")}</div>
    ${focus.length ? focus.map((task) => {
      const w = task.workerId ? workerById.get(task.workerId) : undefined;
      return `<div class="dp-list-row">
        <strong>${escapeHtml(task.title)}</strong>
        <span>${escapeHtml(STATUS_LABEL[task.status] ?? task.status)} · ${task.progress}%</span>
        <span>${escapeHtml(w?.name ?? "未指派")}</span>
        ${task.result ? `<span>${escapeHtml(task.result.slice(0, 80))}</span>` : ""}
      </div>`;
    }).join("") : `<div class="modal-hint">${tHtml("今天暂无待办任务，去调度台派单。")}</div>`}
    <div class="account-section-title">${tHtml("今日日报（{0} 条）", reportsToday.length)}</div>
    ${reportsToday.length ? reportsToday.map((r) => `<div class="dp-list-row">
        <strong>${escapeHtml(workerById.get(r.workerId)?.name ?? r.workerId)}</strong>
        <span>${escapeHtml(r.completion.slice(0, 120))}${r.blockers ? ` · ${tHtml("阻塞：{0}", escapeHtml(r.blockers.slice(0, 60)))}` : ""}</span>
      </div>`).join("") : `<div class="modal-hint">${tHtml("今日暂无日报，在调度台「日报 / 通知」提交。")}</div>`}`;
}

export function bindTodayPanel(rerender: () => void, openDispatch: () => void): void {
  document.querySelector("#today-refresh-btn")?.addEventListener("click", () => {
    void loadTodayBoard(rerender);
  });
  document.querySelector("#today-open-dispatch-btn")?.addEventListener("click", openDispatch);
}
