// 私密收藏 — 姚总 2026-12-28 指示并入 Labs（原空间方案改 Labs 内模块）。
// 数据存本机 localStorage（Labs 无空间数据库；刷新/重启不丢，不跨端同步）。
// 只存链接卡片，不内嵌图片；简介默认模糊，点一下显示。
// 今日精选：条目须带可核实的发布时间/点赞/转发；无今日条目如实显示「今日未找到」，不拿旧帖凑数。
// 每日约 10:24 自动抓取已接入（姚总 2026-12-29）：定时检索结果写入精选源
// JSON，Labs 打开今日区经 Rust 命令拉取校验后入库；找不到如实显示未找到。
import { invoke } from "@tauri-apps/api/core";
import { escapeHtml } from "./i18n";

const DAILY_FEED_URL = "https://raw.githubusercontent.com/mrdaqiezi-sys/muse-ranch-bell-worker2/main/daily-pick.json";
let dailySyncState = "";
let dailySyncTried = "";

interface Item {
  id: string; url: string; title: string; site: string; category: string;
  tags: string[]; note: string; star: boolean; pinned: boolean; createdAt: number;
}
interface DailyPick {
  id: string; date: string; url: string; publishedAt: string;
  likes: number | null; reposts: number | null; note: string; title?: string;
}
interface Store { items: Item[]; daily: DailyPick[]; pinHash: string; blurAll: boolean }

const KEY = "mrylabs.privateCollection.v1";
type Tab = "today" | "collection" | "add" | "history" | "privacy";
let tab: Tab = "today";
let unlocked = false;
let search = "";
let categoryFilter = "全部";
let editingId = "";
const revealed = new Set<string>();
const scrollPos: Partial<Record<Tab, number>> = {};
let notice = "";

function load(): Store {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) || "{}") as Partial<Store>;
    return {
      items: Array.isArray(raw.items) ? raw.items : [],
      daily: Array.isArray(raw.daily) ? raw.daily : [],
      pinHash: typeof raw.pinHash === "string" ? raw.pinHash : "",
      blurAll: Boolean(raw.blurAll),
    };
  } catch { return { items: [], daily: [], pinHash: "", blurAll: false }; }
}
function save(s: Store): void { localStorage.setItem(KEY, JSON.stringify(s)); }
function todayKey(): string {
  const d = new Date(); const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}
function uid(): string { return `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`; }

export function detectCategory(url: string): { site: string; category: string } {
  let host = "";
  try { host = new URL(url).hostname.replace(/^www\./, "").toLowerCase(); } catch { return { site: "未知站点", category: "其他" }; }
  const map: Array<[RegExp, string, string]> = [
    [/(^|\.)x\.com$|(^|\.)twitter\.com$/, "X", "社交"],
    [/(^|\.)youtube\.com$|(^|\.)youtu\.be$/, "YouTube", "视频"],
    [/(^|\.)bilibili\.com$/, "Bilibili", "视频"],
    [/(^|\.)github\.com$/, "GitHub", "代码"],
    [/(^|\.)reddit\.com$/, "Reddit", "论坛"],
    [/(^|\.)instagram\.com$/, "Instagram", "社交"],
    [/(^|\.)t\.me$/, "Telegram", "社交"],
    [/(^|\.)pixiv\.net$/, "Pixiv", "图片"],
  ];
  for (const [re, site, category] of map) if (re.test(host)) return { site, category };
  return { site: host, category: "其他" };
}

async function hashPin(pin: string): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(`mrylabs-pc:${pin}`));
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function cardHtml(it: Item, blurAll: boolean): string {
  const hidden = blurAll || !revealed.has(it.id);
  return `<div class="pc-card">
    <div class="pc-card-main ${hidden ? "pc-blurred" : ""}" data-pc-reveal="${escapeHtml(it.id)}" role="button" tabindex="0" title="点一下显示/隐藏简介">
      <div class="pc-card-title">${it.pinned ? "📌 " : ""}${escapeHtml(it.title || it.site)}</div>
      <div class="pc-card-meta">${escapeHtml(it.site)} · ${escapeHtml(it.category)}${it.tags.length ? ` · ${it.tags.map((x) => `#${escapeHtml(x)}`).join(" ")}` : ""}</div>
      ${it.note ? `<div class="pc-card-note">${escapeHtml(it.note)}</div>` : ""}
      <div class="pc-card-url">${escapeHtml(it.url)}</div>
    </div>
    <div class="pc-card-actions">
      <a class="pc-btn" href="${escapeHtml(it.url)}" target="_blank" rel="noopener noreferrer">打开</a>
      <button class="pc-btn" type="button" data-pc-star="${escapeHtml(it.id)}" aria-label="星标">${it.star ? "★" : "☆"}</button>
      <button class="pc-btn" type="button" data-pc-pin="${escapeHtml(it.id)}">${it.pinned ? "取消置顶" : "置顶"}</button>
      <button class="pc-btn" type="button" data-pc-edit="${escapeHtml(it.id)}">编辑</button>
      <button class="pc-btn pc-danger" type="button" data-pc-del="${escapeHtml(it.id)}">删除</button>
    </div>
  </div>`;
}

function dailyHtml(p: DailyPick | undefined, blurAll: boolean): string {
  if (!p) return `<div class="pc-empty">今日未找到<br><span>没有符合三天内发布、点赞转发可核实的精选，不拿旧帖凑数。</span></div>`;
  const hidden = blurAll && !revealed.has(p.id);
  const fmt = (n: number | null) => n == null ? "不明" : n >= 10000 ? `${(n / 10000).toFixed(1)}万` : n >= 1000 ? `${(n / 1000).toFixed(1)}K` : String(n);
  return `<div class="pc-card">
    <div class="pc-card-main ${hidden ? "pc-blurred" : ""}" data-pc-reveal="${escapeHtml(p.id)}" role="button" tabindex="0" title="点一下显示/隐藏">
      <div class="pc-card-title">${escapeHtml(p.title || `今日精选 · ${p.date}`)}</div>
      <div class="pc-card-meta">发布 ${escapeHtml(p.publishedAt || "不明")} · 点赞 ${fmt(p.likes)} · 转发 ${fmt(p.reposts)}</div>
      ${p.note ? `<div class="pc-card-note">${escapeHtml(p.note)}</div>` : ""}
      <div class="pc-card-url">${escapeHtml(p.url)}</div>
    </div>
    <div class="pc-card-actions">
      <a class="pc-btn" href="${escapeHtml(p.url)}" target="_blank" rel="noopener noreferrer">打开原帖</a>
      <button class="pc-btn" type="button" data-pc-daily-copy="${escapeHtml(p.id)}">复制链接</button>
      <button class="pc-btn" type="button" data-pc-daily-save-item="${escapeHtml(p.id)}">存入收藏</button>
    </div>
  </div>`;
}

export function renderPrivateCollection(): string {
  const s = load();
  const head = `<div class="dp-head"><div>
      <div class="modal-title">私密收藏</div>
      <div class="modal-desc">只存链接卡片 · 简介默认模糊 · 数据存本机</div>
    </div><div class="dp-head-actions">
      <button id="modal-cancel-btn" class="btn primary" type="button">关闭</button>
    </div></div>`;

  if (s.pinHash && !unlocked) {
    return `${head}<div class="pc-body"><div class="pc-pin">
      <div class="pc-pin-title">输入 PIN</div>
      <input id="pc-pin-input" class="pc-input pc-pin-input" type="password" inputmode="numeric" autocomplete="off" placeholder="PIN" />
      <button id="pc-pin-unlock" class="btn primary pc-wide" type="button">解锁</button>
      ${notice ? `<div class="pc-notice">${escapeHtml(notice)}</div>` : ""}
    </div></div>`;
  }

  const todayPicks = s.daily.filter((d) => d.date === todayKey());
  const todayPick = todayPicks[0];
  let body = "";
  if (tab === "today") {
    body = `<div class="pc-section">${todayKey()} · 今日精选 ${todayPicks.length} 条 · 每日约 10:24 自动精选${dailySyncState ? ` · ${escapeHtml(dailySyncState)}` : ""}</div>${todayPicks.length ? todayPicks.map((p) => dailyHtml(p, s.blurAll)).join("") : dailyHtml(undefined, s.blurAll)}<button id="pc-daily-refresh" class="btn pc-wide" type="button">立即同步今日精选</button>${notice ? `<div class="pc-notice">${escapeHtml(notice)}</div>` : ""}`;
  } else if (tab === "collection") {
    const cats = ["全部", ...new Set(s.items.map((i) => i.category))];
    const q = search.trim().toLowerCase();
    const list = s.items
      .filter((i) => categoryFilter === "全部" || i.category === categoryFilter)
      .filter((i) => !q || `${i.title} ${i.url} ${i.site} ${i.tags.join(" ")} ${i.note}`.toLowerCase().includes(q))
      .sort((a, b) => Number(b.pinned) - Number(a.pinned) || Number(b.star) - Number(a.star) || b.createdAt - a.createdAt);
    body = `<div class="pc-tools">
        <input id="pc-search" class="pc-input" type="search" placeholder="搜索标题/链接/标签/备注" value="${escapeHtml(search)}" />
        <select id="pc-category" class="pc-input">${cats.map((c) => `<option ${c === categoryFilter ? "selected" : ""}>${escapeHtml(c)}</option>`).join("")}</select>
      </div>
      ${list.length ? list.map((i) => cardHtml(i, s.blurAll)).join("") : `<div class="pc-empty">暂无收藏<br><span>点底部 + 粘贴链接存入。</span></div>`}`;
  } else if (tab === "add") {
    const ed = s.items.find((i) => i.id === editingId);
    body = `<div class="pc-form">
      <div class="pc-section">${ed ? "编辑收藏" : "添加收藏"}</div>
      <input id="pc-add-url" class="pc-input" type="url" placeholder="粘贴链接 https://…" value="${escapeHtml(ed?.url ?? "")}" />
      <input id="pc-add-title" class="pc-input" placeholder="标题（可空，自动用站点名）" value="${escapeHtml(ed?.title ?? "")}" />
      <input id="pc-add-tags" class="pc-input" placeholder="标签，逗号分隔" value="${escapeHtml(ed?.tags.join(",") ?? "")}" />
      <textarea id="pc-add-note" class="pc-input" rows="3" placeholder="备注">${escapeHtml(ed?.note ?? "")}</textarea>
      <label class="pc-check"><input id="pc-add-pinned" type="checkbox" ${ed?.pinned ? "checked" : ""} /> 置顶</label>
      <button id="pc-add-save" class="btn primary pc-wide" type="button">${ed ? "保存修改" : "存入收藏库"}</button>
      ${ed ? `<button id="pc-edit-cancel" class="btn pc-wide" type="button">取消编辑</button>` : ""}
      <div class="pc-section">记录今日精选（须可核实）</div>
      <input id="pc-daily-url" class="pc-input" type="url" placeholder="X 帖子链接" />
      <input id="pc-daily-published" class="pc-input" placeholder="发布时间，如 2026-12-28 09:30" />
      <div class="pc-row">
        <input id="pc-daily-likes" class="pc-input" type="number" min="0" placeholder="点赞数" />
        <input id="pc-daily-reposts" class="pc-input" type="number" min="0" placeholder="转发数" />
      </div>
      <button id="pc-daily-save" class="btn pc-wide" type="button">存为今日精选</button>
      ${notice ? `<div class="pc-notice">${escapeHtml(notice)}</div>` : ""}
    </div>`;
  } else if (tab === "history") {
    const past = [...s.daily].sort((a, b) => b.date.localeCompare(a.date) || (b.likes ?? 0) - (a.likes ?? 0));
    const dates = [...new Set(past.map((p) => p.date))];
    body = past.length
      ? dates.map((date) => { const list = past.filter((p) => p.date === date); return `<div class="pc-section">${escapeHtml(date)} · ${list.length} 条</div>${list.map((p) => dailyHtml(p, s.blurAll)).join("")}`; }).join("")
      : `<div class="pc-empty">暂无往日精选</div>`;
  } else {
    body = `<div class="pc-form">
      <div class="pc-section">隐私</div>
      <button id="pc-blur-toggle" class="btn pc-wide" type="button">防窥模式：${s.blurAll ? "开（全部模糊）" : "关"}</button>
      <div class="pc-section">PIN 锁（本机校验，存哈希不存明文）</div>
      <input id="pc-pin-new" class="pc-input" type="password" inputmode="numeric" autocomplete="off" placeholder="${s.pinHash ? "输入新 PIN 修改" : "设置 PIN（4 位以上）"}" />
      <button id="pc-pin-set" class="btn pc-wide" type="button">${s.pinHash ? "修改 PIN" : "设置 PIN"}</button>
      ${s.pinHash ? `<button id="pc-pin-clear" class="btn pc-wide" type="button">关闭 PIN 锁</button>
      <button id="pc-lock-now" class="btn pc-wide" type="button">立即锁定</button>` : ""}
      ${notice ? `<div class="pc-notice">${escapeHtml(notice)}</div>` : ""}
    </div>`;
  }

  const navBtn = (t: Tab, label: string, badge = "") =>
    `<button class="pc-nav-item ${tab === t ? "active" : ""}" type="button" data-pc-tab="${t}"><span class="pc-nav-label">${label}</span>${badge}</button>`;
  return `${head}
    <div class="pc-body" id="pc-scroll">${body}</div>
    <nav class="pc-bottom-nav" aria-label="私密收藏导航">
      ${navBtn("today", "今日", todayPick ? `<span class="pc-dot"></span>` : "")}
      ${navBtn("collection", "收藏", s.items.length ? `<span class="pc-badge">${s.items.length}</span>` : "")}
      <button class="pc-nav-add ${tab === "add" ? "active" : ""}" type="button" data-pc-tab="add" aria-label="添加">+</button>
      ${navBtn("history", "往日")}
      ${navBtn("privacy", "隐私")}
    </nav>`;
}

async function syncDailyPick(rerender: () => void): Promise<void> {
  dailySyncState = "同步中…"; rerender();
  try {
    type FeedItem = { url?: string; publishedAt?: string; likes?: number | null; reposts?: number | null; note?: string; title?: string };
    const feed = await invoke<{ date?: string; found?: boolean; items?: FeedItem[] } & FeedItem>(
      "private_collection_fetch_daily", { url: `${DAILY_FEED_URL}?t=${Date.now()}` });
    const rawItems: FeedItem[] = Array.isArray(feed.items) && feed.items.length ? feed.items : [feed];
    const validItems = rawItems.filter((it) => {
      const pub = new Date(String(it.publishedAt || "").replace(" ", "T"));
      return feed.found !== false && /^https?:\/\//i.test(it.url || "")
        && feed.date === todayKey() && !Number.isNaN(pub.getTime())
        && Date.now() - pub.getTime() <= 72 * 3600_000 && pub.getTime() <= Date.now()
        && typeof it.likes === "number" && typeof it.reposts === "number";
    });
    if (!validItems.length) { dailySyncState = "今日未找到（源已同步，无符合条目）"; rerender(); return; }
    const s = load();
    s.daily = s.daily.filter((d) => d.date !== todayKey());
    for (const it of validItems) {
      s.daily.push({ id: uid(), date: todayKey(), url: it.url!, publishedAt: it.publishedAt!, likes: it.likes!, reposts: it.reposts!, note: it.note || "", title: it.title || "" });
    }
    save(s); dailySyncState = `已同步 ${validItems.length} 条`; rerender();
  } catch (e) {
    dailySyncTried = ""; // 失败后重开今日区自动重试，不卡死无反应
    const msg = e instanceof Error ? e.message : String(e);
    dailySyncState = /not allowed|permission|unknown command/i.test(msg)
      ? "同步失败：当前版本未含桥接，请更新到最新版后重试"
      : `同步失败：${msg}（点下方按钮重试）`;
    rerender();
  }
}

export function bindPrivateCollection(rerender: () => void): void {
  if (tab === "today" && dailySyncTried !== todayKey()) {
    dailySyncTried = todayKey();
    void syncDailyPick(rerender);
  }
  document.querySelector("#pc-daily-refresh")?.addEventListener("click", (e) => {
    const btn = e.currentTarget as HTMLButtonElement;
    btn.disabled = true; btn.textContent = "同步中…";
    void syncDailyPick(rerender);
  });
  const scroller = document.querySelector<HTMLElement>("#pc-scroll");
  if (scroller && scrollPos[tab] != null) scroller.scrollTop = scrollPos[tab]!;
  const rerenderKeep = () => { if (scroller) scrollPos[tab] = scroller.scrollTop; rerender(); };

  document.querySelectorAll<HTMLElement>("[data-pc-tab]").forEach((el) => {
    el.addEventListener("click", () => {
      const next = el.dataset.pcTab as Tab;
      if (scroller) scrollPos[tab] = scroller.scrollTop;
      if (next === tab) { scrollPos[tab] = 0; if (scroller) scroller.scrollTop = 0; return; }
      tab = next; notice = ""; rerender();
    });
    el.addEventListener("dblclick", () => { scrollPos[tab] = 0; if (scroller) scroller.scrollTop = 0; });
  });

  document.querySelectorAll<HTMLElement>("[data-pc-reveal]").forEach((el) => {
    el.addEventListener("click", () => {
      const id = el.dataset.pcReveal!;
      if (revealed.has(id)) revealed.delete(id); else revealed.add(id);
      rerenderKeep();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-pc-daily-copy]").forEach((el) => {
    el.addEventListener("click", async () => {
      const p = load().daily.find((d) => d.id === el.dataset.pcDailyCopy);
      if (!p) return;
      try { await navigator.clipboard.writeText(p.url); notice = "链接已复制"; }
      catch { notice = `复制失败，链接：${p.url}`; }
      rerenderKeep();
    });
  });
  document.querySelectorAll<HTMLElement>("[data-pc-daily-save-item]").forEach((el) => {
    el.addEventListener("click", () => {
      const s = load();
      const p = s.daily.find((d) => d.id === el.dataset.pcDailySaveItem);
      if (!p) return;
      if (s.items.some((i) => i.url === p.url)) { notice = "已在收藏库"; rerenderKeep(); return; }
      const { site, category } = detectCategory(p.url);
      s.items.unshift({ id: uid(), url: p.url, title: p.title || site, site, category, tags: ["今日精选"], note: p.note, star: false, pinned: false, createdAt: Date.now() });
      save(s); notice = "已存入收藏库"; rerenderKeep();
    });
  });

  const val = (id: string) => (document.querySelector<HTMLInputElement | HTMLTextAreaElement>(id)?.value ?? "").trim();

  document.querySelector("#pc-pin-unlock")?.addEventListener("click", async () => {
    const s = load();
    if ((await hashPin(val("#pc-pin-input"))) === s.pinHash) { unlocked = true; notice = ""; }
    else notice = "PIN 不正确";
    rerender();
  });
  document.querySelector("#pc-search")?.addEventListener("input", (e) => {
    search = (e.target as HTMLInputElement).value;
    const pos = (e.target as HTMLInputElement).selectionStart;
    rerenderKeep();
    const input = document.querySelector<HTMLInputElement>("#pc-search");
    input?.focus(); if (pos != null) input?.setSelectionRange(pos, pos);
  });
  document.querySelector("#pc-category")?.addEventListener("change", (e) => {
    categoryFilter = (e.target as HTMLSelectElement).value; rerenderKeep();
  });

  document.querySelector("#pc-add-save")?.addEventListener("click", () => {
    const url = val("#pc-add-url");
    if (!/^https?:\/\//i.test(url)) { notice = "请粘贴 http/https 链接"; rerenderKeep(); return; }
    const s = load();
    const { site, category } = detectCategory(url);
    const data = {
      url, title: val("#pc-add-title") || site, site, category,
      tags: val("#pc-add-tags").split(/[,，]/).map((x) => x.trim()).filter(Boolean),
      note: val("#pc-add-note"),
      pinned: Boolean(document.querySelector<HTMLInputElement>("#pc-add-pinned")?.checked),
    };
    if (editingId) {
      const it = s.items.find((i) => i.id === editingId);
      if (it) Object.assign(it, data);
      editingId = ""; notice = "已保存修改";
    } else {
      s.items.unshift({ id: uid(), star: false, createdAt: Date.now(), ...data });
      notice = "已存入收藏库";
    }
    save(s); tab = "collection"; rerender();
  });
  document.querySelector("#pc-edit-cancel")?.addEventListener("click", () => { editingId = ""; tab = "collection"; rerender(); });

  document.querySelector("#pc-daily-save")?.addEventListener("click", () => {
    const url = val("#pc-daily-url");
    const publishedAt = val("#pc-daily-published");
    const likesRaw = val("#pc-daily-likes"); const repostsRaw = val("#pc-daily-reposts");
    if (!/^https?:\/\//i.test(url) || !publishedAt || likesRaw === "" || repostsRaw === "") {
      notice = "今日精选须填链接、发布时间、点赞、转发（可核实），缺一不存"; rerenderKeep(); return;
    }
    const pub = new Date(publishedAt.replace(" ", "T"));
    if (Number.isNaN(pub.getTime()) || Date.now() - pub.getTime() > 72 * 3600_000 || pub.getTime() > Date.now()) {
      notice = "发布时间不在三天（72 小时）内，不存为今日精选"; rerenderKeep(); return;
    }
    const s = load();
    s.daily = s.daily.filter((d) => !(d.date === todayKey() && d.url === url));
    s.daily.push({ id: uid(), date: todayKey(), url, publishedAt, likes: Number(likesRaw), reposts: Number(repostsRaw), note: "" });
    save(s); tab = "today"; notice = ""; rerender();
  });

  const mutate = (attr: string, fn: (s: Store, id: string) => void) => {
    document.querySelectorAll<HTMLElement>(`[data-pc-${attr}]`).forEach((el) => {
      el.addEventListener("click", () => {
        const s = load(); fn(s, el.dataset[`pc${attr[0].toUpperCase()}${attr.slice(1)}`]!); save(s); rerenderKeep();
      });
    });
  };
  mutate("star", (s, id) => { const it = s.items.find((i) => i.id === id); if (it) it.star = !it.star; });
  mutate("pin", (s, id) => { const it = s.items.find((i) => i.id === id); if (it) it.pinned = !it.pinned; });
  mutate("del", (s, id) => { s.items = s.items.filter((i) => i.id !== id); });
  document.querySelectorAll<HTMLElement>("[data-pc-edit]").forEach((el) => {
    el.addEventListener("click", () => { editingId = el.dataset.pcEdit!; tab = "add"; rerender(); });
  });

  document.querySelector("#pc-blur-toggle")?.addEventListener("click", () => {
    const s = load(); s.blurAll = !s.blurAll; save(s); rerenderKeep();
  });
  document.querySelector("#pc-pin-set")?.addEventListener("click", async () => {
    const pin = val("#pc-pin-new");
    if (pin.length < 4) { notice = "PIN 至少 4 位"; rerenderKeep(); return; }
    const s = load(); s.pinHash = await hashPin(pin); save(s); unlocked = true; notice = "PIN 已设置，打开私密收藏先输 PIN"; rerenderKeep();
  });
  document.querySelector("#pc-pin-clear")?.addEventListener("click", () => {
    const s = load(); s.pinHash = ""; save(s); notice = "PIN 锁已关闭"; rerenderKeep();
  });
  document.querySelector("#pc-lock-now")?.addEventListener("click", () => { unlocked = false; rerender(); });
}
