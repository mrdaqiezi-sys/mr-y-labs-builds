// Mr.Y Labs 群聊语音升级：语音电话 + 语音消息。
// 语音电话 = 实时通话界面：说话经系统语音识别转文字发到群聊，
// 群成员 AI 回复后用系统语音朗读，朗读完自动继续听，形成连续对话。
// 语音消息 = 录音后作为音频附件发到群聊（走既有附件通道）。
// 无识别引擎时如实提示并可改用语音消息，不假装通话成功。

export interface GroupVoiceReply {
  id: string;
  senderName: string;
  content: string;
  done: boolean;
}

export interface GroupVoiceHooks {
  groupName: () => string;
  memberNames: () => string[];
  sendText: (text: string) => Promise<void>;
  sendVoiceFile: (file: File) => Promise<void>;
  repliesSince: (sinceMs: number) => GroupVoiceReply[];
  notify: (msg: string) => void;
}

type CallState = "idle" | "dialing" | "listening" | "waiting" | "speaking" | "muted" | "ended";

let hooks: GroupVoiceHooks | null = null;
let overlay: HTMLElement | null = null;
let state: CallState = "idle";
let recognition: any = null;
let startedAt = 0;
let timer: number | null = null;
let pollTimer: number | null = null;
let spokenIds = new Set<string>();
let callSinceMs = 0;
let muted = false;
let speakerOn = true;

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c] as string));
}

function recognitionCtor(): any {
  const w = window as any;
  return w.SpeechRecognition || w.webkitSpeechRecognition || null;
}

export function voiceCallSupported(): boolean {
  return Boolean(recognitionCtor()) && Boolean(navigator.mediaDevices?.getUserMedia);
}

function setStatus(text: string): void {
  const el = overlay?.querySelector<HTMLElement>("#gv-status");
  if (el) el.textContent = text;
}
function setTranscript(text: string): void {
  const el = overlay?.querySelector<HTMLElement>("#gv-transcript");
  if (el) el.textContent = text;
}
function fmtDur(ms: number): string {
  const s = Math.floor(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

function speak(text: string, onDone: () => void): void {
  const clean = text.replace(/[#>*`_~|]/g, "").replace(/\s+/g, " ").trim().slice(0, 600);
  if (!clean || !speakerOn || !("speechSynthesis" in window)) { onDone(); return; }
  state = "speaking";
  setStatus("对方正在说话…");
  const u = new SpeechSynthesisUtterance(clean);
  u.lang = "zh-CN";
  u.rate = 1.05;
  u.onend = onDone;
  u.onerror = onDone;
  window.speechSynthesis.cancel();
  window.speechSynthesis.speak(u);
}

function pollReplies(): void {
  if (!hooks || state === "idle" || state === "ended") return;
  const fresh = hooks.repliesSince(callSinceMs).filter((r) => r.done && r.content.trim() && !spokenIds.has(r.id));
  if (fresh.length === 0) return;
  const r = fresh[0];
  spokenIds.add(r.id);
  setTranscript(`${r.senderName}：${r.content.slice(0, 200)}`);
  speak(r.content, () => {
    if (state !== "idle" && state !== "ended" && !muted) startListening();
  });
}

function startListening(): void {
  const Ctor = recognitionCtor();
  if (!Ctor || !hooks) return;
  stopRecognition();
  recognition = new Ctor();
  recognition.lang = "zh-CN";
  recognition.interimResults = true;
  recognition.continuous = false;
  state = muted ? "muted" : "listening";
  setStatus(muted ? "已静音" : "正在听，请说话…");
  recognition.onresult = (ev: any) => {
    let interim = "";
    let final = "";
    for (const res of ev.results) {
      if (res.isFinal) final += res[0].transcript;
      else interim += res[0].transcript;
    }
    if (interim) setTranscript(interim);
    if (final.trim()) {
      setTranscript(`我：${final.trim()}`);
      state = "waiting";
      setStatus("已发送，等待群成员回复…");
      callSinceMs = Date.now() - 1000;
      void hooks?.sendText(final.trim()).catch((e) => {
        setStatus(`发送失败：${String(e)}`);
        if (!muted) startListening();
      });
    }
  };
  recognition.onerror = (ev: any) => {
    if (state === "idle" || state === "ended" || muted) return;
    if (ev?.error === "not-allowed" || ev?.error === "service-not-allowed") {
      setStatus("麦克风/语音识别权限被拒绝，请在系统设置允许后重试");
      return;
    }
    // no-speech 等短暂错误：自动重听，保持通话
    window.setTimeout(() => { if (state === "listening") startListening(); }, 600);
  };
  recognition.onend = () => {
    if (state === "listening" && !muted) {
      window.setTimeout(() => { if (state === "listening") startListening(); }, 300);
    }
  };
  try { recognition.start(); } catch { /* already started */ }
}

function stopRecognition(): void {
  try { recognition?.stop(); } catch { /* noop */ }
  recognition = null;
}

export function endVoiceCall(): void {
  state = "ended";
  stopRecognition();
  if ("speechSynthesis" in window) window.speechSynthesis.cancel();
  if (timer) window.clearInterval(timer);
  if (pollTimer) window.clearInterval(pollTimer);
  timer = null; pollTimer = null;
  overlay?.remove();
  overlay = null;
  state = "idle";
  muted = false;
}

export async function startVoiceCall(h: GroupVoiceHooks): Promise<void> {
  hooks = h;
  if (overlay) return;
  if (!navigator.mediaDevices?.getUserMedia) {
    h.notify("当前设备不支持麦克风，无法语音通话");
    return;
  }
  // 先真实申请麦克风权限，失败如实报错，不假装接通
  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  } catch {
    h.notify("麦克风权限被拒绝，请在系统设置允许 Mr.Y Labs 使用麦克风后重试");
    return;
  }
  stream.getTracks().forEach((t) => t.stop());
  if (!recognitionCtor()) {
    h.notify("当前系统无语音识别引擎，语音电话不可用；可点麦克风发语音消息");
    return;
  }
  startedAt = Date.now();
  callSinceMs = Date.now();
  spokenIds = new Set();
  muted = false; speakerOn = true;
  state = "dialing";
  const members = h.memberNames();
  overlay = document.createElement("div");
  overlay.id = "group-voice-call";
  overlay.innerHTML = `
    <div class="gv-card">
      <div class="gv-avatar">📞</div>
      <div class="gv-title">${esc(h.groupName())} · 语音电话</div>
      <div class="gv-members">${esc(members.slice(0, 6).join("、") || "群成员")}</div>
      <div id="gv-timer" class="gv-timer">00:00</div>
      <div id="gv-status" class="gv-status">正在接通…</div>
      <div id="gv-transcript" class="gv-transcript"></div>
      <div class="gv-actions">
        <button id="gv-mute" type="button" class="gv-btn">静音</button>
        <button id="gv-hangup" type="button" class="gv-btn gv-hangup">挂断</button>
        <button id="gv-speaker" type="button" class="gv-btn">扬声器开</button>
      </div>
      <div class="gv-hint">说话自动转文字发到群聊，成员回复自动朗读</div>
    </div>`;
  document.body.appendChild(overlay);
  overlay.querySelector("#gv-hangup")?.addEventListener("click", () => endVoiceCall());
  overlay.querySelector("#gv-mute")?.addEventListener("click", (ev) => {
    muted = !muted;
    (ev.currentTarget as HTMLElement).textContent = muted ? "取消静音" : "静音";
    if (muted) { stopRecognition(); state = "muted"; setStatus("已静音"); }
    else startListening();
  });
  overlay.querySelector("#gv-speaker")?.addEventListener("click", (ev) => {
    speakerOn = !speakerOn;
    (ev.currentTarget as HTMLElement).textContent = speakerOn ? "扬声器开" : "扬声器关";
    if (!speakerOn && "speechSynthesis" in window) window.speechSynthesis.cancel();
  });
  timer = window.setInterval(() => {
    const el = overlay?.querySelector<HTMLElement>("#gv-timer");
    if (el) el.textContent = fmtDur(Date.now() - startedAt);
  }, 500);
  pollTimer = window.setInterval(pollReplies, 1200);
  setStatus("已接通");
  startListening();
}

// ---- 语音消息：录音 → 音频附件 ----
let recorder: MediaRecorder | null = null;
let recChunks: Blob[] = [];
let recStream: MediaStream | null = null;
let recStartedAt = 0;

export function isRecordingVoice(): boolean { return recorder?.state === "recording"; }

export async function toggleVoiceMessage(h: GroupVoiceHooks, btn?: HTMLElement | null): Promise<void> {
  hooks = h;
  if (recorder?.state === "recording") { recorder.stop(); return; }
  if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
    h.notify("当前设备不支持录音");
    return;
  }
  try {
    recStream = await navigator.mediaDevices.getUserMedia({ audio: true });
  } catch {
    h.notify("麦克风权限被拒绝，请在系统设置允许后重试");
    return;
  }
  const mime = ["audio/webm;codecs=opus", "audio/webm", "audio/mp4", "audio/ogg"].find((m) => {
    try { return MediaRecorder.isTypeSupported(m); } catch { return false; }
  });
  recorder = new MediaRecorder(recStream, mime ? { mimeType: mime } : undefined);
  recChunks = [];
  recStartedAt = Date.now();
  recorder.ondataavailable = (e) => { if (e.data.size > 0) recChunks.push(e.data); };
  recorder.onstop = () => {
    recStream?.getTracks().forEach((t) => t.stop());
    recStream = null;
    const secs = Math.max(1, Math.round((Date.now() - recStartedAt) / 1000));
    if (btn) btn.textContent = "🎤";
    const type = recorder?.mimeType || "audio/webm";
    const ext = type.includes("mp4") ? "m4a" : type.includes("ogg") ? "ogg" : "webm";
    const blob = new Blob(recChunks, { type });
    recorder = null;
    if (blob.size < 1000) { h.notify("录音太短，未发送"); return; }
    const file = new File([blob], `语音消息-${secs}秒.${ext}`, { type });
    void h.sendVoiceFile(file).catch((e) => h.notify(`语音发送失败：${String(e)}`));
  };
  recorder.start();
  if (btn) btn.textContent = "⏹";
  h.notify("正在录音，再点麦克风结束并发送");
  window.setTimeout(() => { if (recorder?.state === "recording") recorder.stop(); }, 120_000);
}
