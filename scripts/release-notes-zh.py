#!/usr/bin/env python3
"""生成中文更新说明：commit 原文不直出。

用法: git log <range> --pretty=format:%s | python3 scripts/release-notes-zh.py <version>
- 标题含中文：去掉 conventional-commit 前缀后保留中文部分。
- 纯英文标题：按类型+关键词映射成中文条目；映射不到用中文兜底条目，
  绝不把英文 commit 原文写进更新说明。
"""
import re
import sys

TYPE_ZH = {
    "feat": "新增", "fix": "修复", "perf": "优化", "refactor": "调整",
    "style": "界面调整", "docs": "文档更新", "chore": "维护更新",
    "build": "构建更新", "ci": "构建更新", "test": "测试完善",
    "release": "版本发布", "revert": "回退调整",
}
SCOPE_ZH = {
    "dispatch": "调度台", "monitor": "状态监测", "ai-monitor": "状态监测",
    "updater": "应用更新", "update": "应用更新", "ios": "iOS 版",
    "android": "安卓版", "mac": "Mac 版", "macos": "Mac 版",
    "windows": "Windows 版", "win": "Windows 版", "clash": "代理",
    "proxy": "代理", "voice": "群聊语音", "today": "今日页",
    "server": "服务器同步", "sync": "同步", "ui": "界面",
}
KEYWORDS = [
    (r"dispatch|board", "调度台"), (r"monitor", "状态监测"),
    (r"\bios\b|ipa", "iOS 版"), (r"android|apk", "安卓版"),
    (r"macos|\bmac\b|dmg", "Mac 版"), (r"windows|nsis|\bexe\b", "Windows 版"),
    (r"updat", "应用更新"), (r"clash|proxy|sing-?box", "代理"),
    (r"voice|call", "群聊语音"), (r"today", "今日页"),
    (r"server|sync", "服务器同步"), (r"login|auth|account", "账号登录"),
    (r"chat|group", "群聊"), (r"perf|speed|lag|stutter", "流畅度"),
    (r"crash|freeze", "闪退问题"), (r"size|layout|responsive|modal|dialog", "弹窗尺寸与布局"),
    (r"drag|click|pointer", "点击与拖拽操作"), (r"notes|changelog", "更新说明"),
    (r"icon|avatar", "图标"), (r"release|publish|\bbuild\b|\bci\b", "构建发布"),
]
CJK = re.compile(r"[一-鿿]")
PREFIX = re.compile(r"^(feat|fix|perf|refactor|style|docs|chore|build|ci|test|release|revert)"
                    r"(?:\(([^)]*)\))?!?:\s*", re.I)


def to_zh(subject: str) -> str:
    subject = subject.strip()
    m = PREFIX.match(subject)
    typ = m.group(1).lower() if m else ""
    scope = (m.group(2) or "").lower() if m else ""
    rest = subject[m.end():] if m else subject
    verb = TYPE_ZH.get(typ, "更新")
    if CJK.search(rest):
        # 中文标题：保留中文部分（截断尾随英文括号说明）
        text = re.split(r"\s*\([A-Za-z][^)]*\)\s*$", rest)[0].strip(" ：:，,。")
        return text if text.startswith(tuple(TYPE_ZH.values())) else f"{verb}：{text}" if typ else text
    topics = []
    if scope in SCOPE_ZH:
        topics.append(SCOPE_ZH[scope])
    low = subject.lower()
    for pat, zh in KEYWORDS:
        if re.search(pat, low) and zh not in topics:
            topics.append(zh)
    if topics:
        return f"{verb}{'、'.join(topics[:3])}" + ("相关问题" if typ == "fix" else "")
    return {"feat": "新增功能与体验改进", "fix": "修复已知问题，提升稳定性"}.get(
        typ, "功能与稳定性改进")


def main() -> None:
    version = sys.argv[1] if len(sys.argv) > 1 else ""
    subjects = [ln for ln in sys.stdin.read().splitlines() if ln.strip()]
    items, seen = [], set()
    for subj in subjects:
        zh = to_zh(subj)
        if zh not in seen:
            seen.add(zh)
            items.append(zh)
    if not items:
        items = ["功能与稳定性改进"]
    lines = [f"Mr.Y Labs {version} 更新说明".strip(), ""]
    lines += [f"- {item}" for item in items[:20]]
    lines += [
        "",
        "安装说明：Windows、Mac、安卓三端同步更新，可在应用内检查更新；"
        "iOS 为未签名 IPA，需自行签名后安装（无法直接在 App Store 下载）。",
    ]
    print("\n".join(lines))


if __name__ == "__main__":
    main()
