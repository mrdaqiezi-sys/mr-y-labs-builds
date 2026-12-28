import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";

const source = new URL("../src-tauri/icons/android/", import.meta.url);
const destination = new URL("../src-tauri/gen/android/app/src/main/res/", import.meta.url);
const configPath = new URL("../src-tauri/tauri.conf.json", import.meta.url);
const { productName } = JSON.parse(readFileSync(configPath, "utf8"));
const zhAppLabel = (productName || "叠号").replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
const enAppLabel = zhAppLabel;

cpSync(source, destination, { recursive: true });

const stringsPath = new URL("values/strings.xml", destination);
const strings = readFileSync(stringsPath, "utf8");
const replaceLabels = (xml, label) =>
  xml.replace(
    /(<string name="(?:app_name|main_activity_title)">)[^<]*(<\/string>)/g,
    (_match, openingTag, closingTag) => `${openingTag}"${label}"${closingTag}`,
  );

const defaultStrings = replaceLabels(strings, enAppLabel);
if (defaultStrings !== strings) {
  writeFileSync(stringsPath, defaultStrings);
}

const zhDir = new URL("values-zh/", destination);
mkdirSync(zhDir, { recursive: true });
const zhStringsPath = new URL("strings.xml", zhDir);
writeFileSync(zhStringsPath, replaceLabels(strings, zhAppLabel));

// 安全加固（gen/ 为生成目录，CI 每次重生成后由本脚本回填）：
// 关闭 Auto Backup（含 Cookie/令牌数据不进云备份），FileProvider 只授权 cache/updates。
const manifestPath = new URL("../src-tauri/gen/android/app/src/main/AndroidManifest.xml", import.meta.url);
try {
  let manifest = readFileSync(manifestPath, "utf8");
  if (!manifest.includes("allowBackup")) {
    manifest = manifest.replace(
      'android:usesCleartextTraffic="${usesCleartextTraffic}">',
      'android:allowBackup="false"\n        android:usesCleartextTraffic="${usesCleartextTraffic}">',
    );
    writeFileSync(manifestPath, manifest);
  }
  // debug 构建占位 cleartext=true 一并改 false，防扫描误报与误用。
  try {
    const gradlePath = new URL("../src-tauri/gen/android/app/build.gradle.kts", import.meta.url);
    const gradle = readFileSync(gradlePath, "utf8");
    const fixed = gradle.replaceAll('manifestPlaceholders["usesCleartextTraffic"] = "true"', 'manifestPlaceholders["usesCleartextTraffic"] = "false"');
    if (fixed !== gradle) writeFileSync(gradlePath, fixed);
  } catch {}
  writeFileSync(
    new URL("xml/file_paths.xml", destination),
    '<?xml version="1.0" encoding="utf-8"?>\n<paths>\n  <cache-path name="updates" path="updates/" />\n</paths>\n',
  );
} catch {
  // gen/android 尚未生成时跳过，CI 生成后会再跑本脚本。
}
