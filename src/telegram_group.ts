// Telegram 群聊 — 姚总 2026-12-29 指示：删除 Labs 内置群聊，转为接入 Telegram 群聊。
// 只打开 Telegram（群邀请链接本机保存 / 网页版），bot token 绝不进包内、不进代码。
import { escapeHtml } from "./i18n";

const KEY = "mrylabs.telegramGroupLink.v1";
let notice = "";

export function loadTelegramGroupLink(): string {
  try { return localStorage.getItem(KEY) || ""; } catch { return ""; }
}

function validTelegramUrl(raw: string): string {
  try {
    const u = new URL(raw.trim());
    const host = u.hostname.toLowerCase();
    if (u.protocol !== "https:") return "";
    if (host === "t.me" || host === "telegram.me" || host === "web.telegram.org") return u.toString();
    return "";
  } catch { return ""; }
}

export function renderTelegramGroup(): string {
  const link = loadTelegramGroupLink();
  const openUrl = validTelegramUrl(link) || "https://web.telegram.org/k/";
  return `<div style="padding:28px;max-width:640px;margin:0 auto;line-height:1.7">
    <div class="modal-title">Telegram 群聊</div>
    <div class="modal-desc">Labs 内置群聊已删除，团队群聊转到 Telegram。点下方按钮打开 Telegram 群聊（未保存邀请链接时打开 Telegram 网页版，登录后进群）。</div>
    ${notice ? `<div class="modal-desc" role="status">${escapeHtml(notice)}</div>` : ""}
    <div style="display:flex;gap:10px;flex-wrap:wrap;margin:18px 0">
      <button class="btn primary" type="button" data-open-external="${escapeHtml(openUrl)}">打开 Telegram 群聊</button>
      <button class="btn" type="button" data-open-external="https://web.telegram.org/k/">打开 Telegram 网页版</button>
    </div>
    <label style="display:block;margin-top:20px">
      <span>群邀请链接（t.me/…，只存本机）</span>
      <input id="tg-group-link-input" type="url" placeholder="https://t.me/+…" value="${escapeHtml(link)}" style="display:block;width:100%;margin-top:8px;padding:10px 12px;border-radius:10px" />
    </label>
    <div style="display:flex;gap:10px;margin-top:12px">
      <button class="btn primary" type="button" id="tg-group-link-save">保存链接</button>
      <button class="btn" type="button" id="tg-group-link-clear">清除</button>
    </div>
    <div class="modal-desc" style="margin-top:16px">说明：机器人任务走 Telegram 群 + 铃仓轮询；这里不保存任何 bot token。</div>
  </div>`;
}

export function bindTelegramGroup(rerender: () => void): void {
  document.querySelector("#tg-group-link-save")?.addEventListener("click", () => {
    const input = document.querySelector<HTMLInputElement>("#tg-group-link-input");
    const url = validTelegramUrl(input?.value || "");
    if (!url) { notice = "链接无效：只接受 https://t.me/… 或 Telegram 网页版链接。"; rerender(); return; }
    try { localStorage.setItem(KEY, url); } catch {}
    notice = "已保存，下次点「打开 Telegram 群聊」直达该群。";
    rerender();
  });
  document.querySelector("#tg-group-link-clear")?.addEventListener("click", () => {
    try { localStorage.removeItem(KEY); } catch {}
    notice = "已清除邀请链接。";
    rerender();
  });
}
