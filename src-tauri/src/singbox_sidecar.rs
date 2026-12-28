use serde_json::{json, Value};
#[cfg(desktop)]
use sha2::{Digest, Sha256};
#[cfg(desktop)]
use std::time::Duration;
#[cfg(desktop)]
use url::Url;

/// Per-process random credentials for sing-box local inbounds.
/// Only handed out inside in-memory local proxy URLs; config files holding
/// them are written 0600. Other local processes get auth failures.
pub fn local_inbound_credentials() -> &'static (String, String) {
  static CREDS: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
  CREDS.get_or_init(|| {
    use rand::rngs::OsRng;
    use rand::RngCore;
    let mut user = [0u8; 8];
    let mut pass = [0u8; 24];
    OsRng.fill_bytes(&mut user);
    OsRng.fill_bytes(&mut pass);
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    (format!("maam-{}", hex(&user)), hex(&pass))
  })
}

pub fn local_proxy_url(port: u16) -> String {
  let (user, pass) = local_inbound_credentials();
  format!("http://{user}:{pass}@127.0.0.1:{port}")
}

fn local_inbound_users() -> Value {
  let (user, pass) = local_inbound_credentials();
  json!([{ "username": user, "password": pass }])
}

fn write_singbox_config_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
  std::fs::write(path, bytes)?;
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
  }
  Ok(())
}

fn percent_decode(raw: &str) -> String {
  percent_decode_bytes(raw.as_bytes())
}

fn percent_decode_bytes(bytes: &[u8]) -> String {
  let mut out = Vec::with_capacity(bytes.len());
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == b'%' && i + 2 < bytes.len() {
      let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
      if let Some(h) = hex {
        if let Ok(val) = u8::from_str_radix(h, 16) {
          out.push(val);
          i += 3;
          continue;
        }
      }
    }
    out.push(bytes[i]);
    i += 1;
  }
  String::from_utf8_lossy(&out).to_string()
}

fn val_as_str(v: &Value) -> Option<String> {
  match v {
    Value::String(s) => {
      let t = s.trim();
      if t.is_empty() {
        None
      } else {
        Some(t.to_string())
      }
    }
    Value::Number(n) => Some(n.to_string()),
    _ => None,
  }
}

fn normalize_vless_flow(raw: &str) -> Option<&'static str> {
  match raw.trim().to_ascii_lowercase().as_str() {
    "xtls-rprx-vision" | "xtls-rprx-vision-udp443" => Some("xtls-rprx-vision"),
    _ => None,
  }
}

fn normalize_vmess_security(raw: &str) -> String {
  let low = raw.trim().to_ascii_lowercase();
  match low.as_str() {
    "auto" | "none" | "zero" | "aes-128-gcm" | "chacha20-poly1305" | "aes-128-cfb" | "legacy" => {
      low
    }
    _ => "auto".to_string(),
  }
}

fn normalize_tuic_congestion_control(raw: &str) -> &'static str {
  match raw.trim().to_ascii_lowercase().as_str() {
    "cubic" => "cubic",
    "new_reno" | "new-reno" | "newreno" => "new_reno",
    _ => "bbr",
  }
}

fn build_hy2_obfs(obfs_type: Option<&str>, obfs_pw: Option<&str>) -> Option<Value> {
  let kind = obfs_type?.trim().to_ascii_lowercase();
  if kind != "salamander" {
    return None;
  }
  let pw = obfs_pw?.trim();
  if pw.is_empty() {
    return None;
  }
  Some(json!({ "type": "salamander", "password": pw }))
}

static ALLOW_SKIP_CERT_VERIFY: std::sync::atomic::AtomicBool =
  std::sync::atomic::AtomicBool::new(false);

pub(crate) fn allow_skip_cert_verify() -> bool {
  // Explicit opt-in only: skip-cert-verify/insecure is ignored by default
  // unless the env var is set.
  ALLOW_SKIP_CERT_VERIFY.load(std::sync::atomic::Ordering::Relaxed)
    || std::env::var("MAAM_ALLOW_SKIP_CERT_VERIFY").is_ok_and(|v| v == "1")
}

pub(crate) fn normalize_fingerprint(raw: &str) -> Option<String> {
  for part in raw.split(',') {
    let fp = part.trim().to_ascii_lowercase();
    match fp.as_str() {
      "chrome" | "firefox" | "edge" | "safari" | "360" | "qq" | "ios" | "android"
      | "random" | "randomized" => {
        return Some(if matches!(fp.as_str(), "random" | "randomized") {
          "chrome".to_string()
        } else {
          fp
        });
      }
      _ => {}
    }
  }
  None
}

pub(crate) fn normalize_alpn_value(v: &Value) -> Vec<String> {
  match v {
    Value::Array(arr) => arr.iter().filter_map(val_as_str).collect(),
    Value::String(s) => s
      .split(',')
      .map(str::trim)
      .filter(|a| !a.is_empty())
      .map(ToString::to_string)
      .collect(),
    _ => Vec::new(),
  }
}

pub(crate) fn normalize_packet_encoding(raw: &str) -> Option<&'static str> {
  match raw.trim().to_ascii_lowercase().as_str() {
    "xudp" => Some("xudp"),
    "packetaddr" | "packet-addr" => Some("packetaddr"),
    _ => None,
  }
}

/// Split ws/httpupgrade early-data (`/path?ed=2048`) into sing-box fields.
pub(crate) fn split_early_data(path: &str) -> (String, Option<u64>) {
  if let Some((base, query)) = path.split_once('?') {
    let mut kept: Vec<&str> = Vec::new();
    let mut ed: Option<u64> = None;
    for pair in query.split('&') {
      if let Some(v) = pair.strip_prefix("ed=") {
        ed = v.parse::<u64>().ok().filter(|n| *n > 0);
      } else if !pair.is_empty() {
        kept.push(pair);
      }
    }
    if ed.is_some() {
      let clean = if kept.is_empty() {
        base.to_string()
      } else {
        format!("{base}?{}", kept.join("&"))
      };
      return (clean, ed);
    }
  }
  (path.to_string(), None)
}

pub(crate) fn first_host(raw: Option<&str>) -> Option<String> {
  raw
    .and_then(|h| h.split(',').next())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(ToString::to_string)
}

pub(crate) fn sanitize_singbox_outbound(ob: &mut serde_json::Map<String, Value>) {
  if !allow_skip_cert_verify() {
    if let Some(tls) = ob.get_mut("tls").and_then(|v| v.as_object_mut()) {
      if tls.remove("insecure").is_some() {
        eprintln!("[proxy] skip-cert-verify ignored (not explicitly enabled)");
      }
    }
  }
  ob.remove("detour");
  ob.remove("bind_interface");
  ob.remove("routing_mark");

  // Normalize transport: early-data split, xhttp unsupported marker removal.
  let transport_kind = ob
    .get("transport")
    .and_then(|t| t.get("type"))
    .and_then(|v| v.as_str())
    .unwrap_or("")
    .to_ascii_lowercase();
  if matches!(transport_kind.as_str(), "ws" | "httpupgrade") {
    if let Some(tr) = ob.get_mut("transport").and_then(|v| v.as_object_mut()) {
      if let Some(path) = tr.get("path").and_then(|v| v.as_str()).map(ToString::to_string) {
        let (clean, ed) = split_early_data(&path);
        if ed.is_some() {
          tr.insert("path".to_string(), json!(clean));
        }
        // Early-data is only an optimization; sending it to a server that
        // does not support it hangs the handshake (verified locally).
        // Strip it unconditionally on the sing-box path.
        tr.remove("max_early_data");
        tr.remove("early_data_header_name");
      }
    }
  }
  if transport_kind == "xhttp" {
    // sing-box has no xhttp transport; keep explicit marker in tag name
    // is handled at parse time. Drop transport rather than fake TCP.
    ob.remove("transport");
  }
  // flow only valid on raw TCP/TLS (vision); strip with ws/grpc/http.
  if matches!(
    transport_kind.as_str(),
    "ws" | "grpc" | "http" | "httpupgrade" | "xhttp"
  ) {
    ob.remove("flow");
  }
  // packet_encoding normalize
  let pe = ob
    .get("packet_encoding")
    .or_else(|| ob.get("packet-encoding"))
    .and_then(|v| v.as_str())
    .and_then(normalize_packet_encoding);
  ob.remove("packet-encoding");
  match pe {
    Some(v) => {
      ob.insert("packet_encoding".to_string(), json!(v));
    }
    None => {
      ob.remove("packet_encoding");
    }
  }
  // TLS normalize: fingerprint, ALPN string form, SNI fallback.
  {
    let server = ob
      .get("server")
      .and_then(|v| v.as_str())
      .unwrap_or("")
      .to_string();
    let ws_host = ob
      .get("transport")
      .and_then(|t| t.get("headers"))
      .and_then(|h| h.get("Host").or_else(|| h.get("host")))
      .and_then(|v| v.as_str())
      .map(ToString::to_string)
      .or_else(|| {
        ob.get("transport")
          .and_then(|t| t.get("host"))
          .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Array(a) => a.first().and_then(|x| x.as_str()).map(ToString::to_string),
            _ => None,
          })
      });
    if let Some(tls) = ob.get_mut("tls").and_then(|v| v.as_object_mut()) {
      if tls.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
        let has_sni = tls
          .get("server_name")
          .and_then(|v| v.as_str())
          .is_some_and(|s| !s.is_empty());
        if !has_sni {
          if let Some(sni) = first_host(ws_host.as_deref()).or_else(|| {
            (!server.is_empty()
              && server.parse::<std::net::IpAddr>().is_err())
            .then(|| server.clone())
          }) {
            tls.insert("server_name".to_string(), json!(sni));
          }
        }
      }
      if let Some(alpn_val) = tls.get("alpn").cloned() {
        let norm = normalize_alpn_value(&alpn_val);
        if norm.is_empty() {
          tls.remove("alpn");
        } else {
          tls.insert("alpn".to_string(), json!(norm));
        }
      }
      if let Some(utls) = tls.get_mut("utls").and_then(|v| v.as_object_mut()) {
        let fp = utls
          .get("fingerprint")
          .and_then(|v| v.as_str())
          .and_then(normalize_fingerprint);
        match fp {
          Some(f) => {
            utls.insert("fingerprint".to_string(), json!(f));
          }
          None => {
            utls.insert("fingerprint".to_string(), json!("chrome"));
          }
        }
      }
    }
  }

  let kind = ob
    .get("type")
    .and_then(|v| v.as_str())
    .unwrap_or("")
    .to_ascii_lowercase();

  match kind.as_str() {
    "vless" => {
      let fixed_flow = ob
        .get("flow")
        .and_then(|v| v.as_str())
        .and_then(normalize_vless_flow);
      match fixed_flow {
        Some(fl) => {
          ob.insert("flow".to_string(), json!(fl));
        }
        None => {
          ob.remove("flow");
        }
      }
      if let Some(tls) = ob.get_mut("tls").and_then(|v| v.as_object_mut()) {
        let has_reality = tls
          .get("reality")
          .and_then(|r| r.get("enabled"))
          .and_then(|v| v.as_bool())
          .unwrap_or(false);
        if has_reality {
          let has_utls = tls
            .get("utls")
            .and_then(|u| u.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
          if !has_utls {
            tls.insert(
              "utls".to_string(),
              json!({ "enabled": true, "fingerprint": "chrome" }),
            );
          }
        }
      }
    }
    "hysteria2" => {
      let valid_obfs = ob.get("obfs").and_then(|v| v.as_object()).and_then(|o| {
        let t = o.get("type").and_then(|v| v.as_str());
        let p = o.get("password").and_then(|v| v.as_str());
        build_hy2_obfs(t, p)
      });
      match valid_obfs {
        Some(v) => {
          ob.insert("obfs".to_string(), v);
        }
        None => {
          ob.remove("obfs");
        }
      }
    }
    "tuic" => {
      if let Some(cc) = ob.get("congestion_control").and_then(|v| v.as_str()) {
        let norm = normalize_tuic_congestion_control(cc);
        ob.insert("congestion_control".to_string(), json!(norm));
      }
    }
    "vmess" => {
      if let Some(sec) = ob.get("security").and_then(|v| v.as_str()) {
        let norm = normalize_vmess_security(sec);
        ob.insert("security".to_string(), json!(norm));
      }
    }
    "anytls" => {
      let needs_tls = !ob
        .get("tls")
        .and_then(|t| t.get("enabled"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      if needs_tls {
        let server = ob
          .get("server")
          .and_then(|v| v.as_str())
          .unwrap_or("")
          .to_string();
        let mut tls = ob
          .get("tls")
          .and_then(|t| t.as_object())
          .cloned()
          .unwrap_or_default();
        tls.insert("enabled".to_string(), json!(true));
        if !server.is_empty() && !tls.contains_key("server_name") {
          tls.insert("server_name".to_string(), json!(server));
        }
        ob.insert("tls".to_string(), Value::Object(tls));
      }
    }
    _ => {}
  }
}

fn is_virtual_tun_iface(name: &str) -> bool {
  let low = name.trim().to_ascii_lowercase();
  if low.is_empty() {
    return true;
  }
  const PREFIXES: &[&str] = &[
    "utun",
    "tun",
    "tap",
    "ppp",
    "ipsec",
    "feth",
    "bridge",
    "gif",
    "stf",
    "wg",
    "tailscale",
    "zt",
    "lo",
  ];
  if PREFIXES.iter().any(|p| low.starts_with(p)) {
    return true;
  }
  const KEYWORDS: &[&str] = &[
    "wintun",
    "clash",
    "mihomo",
    "sing-box",
    "shadowrocket",
    "wireguard",
    "tailscale",
    "zerotier",
    "vpn",
    "nekoray",
    "v2ray",
    "tap-windows",
    "meta",
    "verge",
    "flclash",
    "virtual",
    "loopback",
  ];
  KEYWORDS.iter().any(|k| low.contains(k))
}

#[cfg(any(all(desktop, target_os = "macos"), test))]
pub fn parse_macos_bypass_interface(netstat_output: &str) -> Option<String> {
  let mut default_routes: Vec<(&str, &str)> = Vec::new();
  let mut has_split_tun_route = false;
  for line in netstat_output.lines() {
    let columns: Vec<&str> = line.split_whitespace().collect();
    let [destination, gateway, flags, iface, ..] = columns.as_slice() else {
      continue;
    };
    if !flags.contains('U') || flags.contains(['R', 'B']) {
      continue;
    }
    if *destination == "default" {
      default_routes.push((*gateway, *iface));
    } else if is_virtual_tun_iface(iface) {
      if destination.starts_with("198.18.") || destination.starts_with("198.18/") {
        has_split_tun_route = true;
      } else if let Some((network, prefix)) = destination.split_once('/') {
        if let Some(first_octet) = network.split('.').next() {
          has_split_tun_route |= matches!(
            (first_octet, prefix),
            ("0" | "128", "1")
              | ("0" | "64" | "128" | "192", "2")
              | ("1", "8")
              | ("2", "7")
              | ("4", "6")
              | ("8", "5")
              | ("16", "4")
              | ("32", "3")
          );
        }
      }
    }
  }
  let (_, primary_if) = *default_routes.first()?;
  if !has_split_tun_route && !is_virtual_tun_iface(primary_if) {
    return None;
  }
  for (gw, iface) in default_routes {
    if is_virtual_tun_iface(iface) {
      continue;
    }
    if let Ok(ip) = gw.split('%').next().unwrap_or(gw).parse::<std::net::IpAddr>() {
      if !ip.is_unspecified() {
        return Some(iface.to_string());
      }
    }
  }
  None
}

#[cfg(any(all(desktop, target_os = "windows"), test))]
pub fn parse_windows_bypass_interface(json_output: &str) -> Option<String> {
  let trimmed = json_output.trim();
  if trimmed.is_empty() {
    return None;
  }
  let val: Value = serde_json::from_str(trimmed).ok()?;
  let items: Vec<&Value> = match &val {
    Value::Array(arr) => arr.iter().collect(),
    Value::Object(_) => vec![&val],
    _ => return None,
  };
  let is_virtual_item = |item: &Value| -> bool {
    let name = item.get("Name").and_then(|v| v.as_str()).unwrap_or("");
    let desc = item.get("Desc").and_then(|v| v.as_str()).unwrap_or("");
    let is_virt = item.get("Virtual").and_then(|v| v.as_bool()).unwrap_or(false);
    is_virt || is_virtual_tun_iface(name) || is_virtual_tun_iface(desc)
  };
  let first = *items.first()?;
  let has_prefix_info = items
    .iter()
    .any(|item| item.get("Prefix").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty()));
  let has_tun_takeover = if has_prefix_info {
    items.iter().any(|item| {
      let prefix = item.get("Prefix").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
      is_virtual_item(item) && matches!(prefix, "" | "0.0.0.0/0" | "0.0.0.0/1" | "128.0.0.0/1")
    })
  } else {
    is_virtual_item(first)
  };
  if !has_tun_takeover {
    return None;
  }
  for item in items {
    if is_virtual_item(item) {
      continue;
    }
    let prefix = item.get("Prefix").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if !prefix.is_empty() && prefix != "0.0.0.0/0" {
      continue;
    }
    let name = item.get("Name").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    let gw = item.get("Gw").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if name.is_empty() {
      continue;
    }
    if let Ok(ip) = gw.split('%').next().unwrap_or(gw).parse::<std::net::IpAddr>() {
      if !ip.is_unspecified() {
        return Some(name.to_string());
      }
    }
  }
  None
}

#[cfg(any(desktop, mobile, test))]
pub(crate) fn has_ipv4_route() -> bool {
  std::net::UdpSocket::bind("0.0.0.0:0")
    .and_then(|sock| {
      sock
        .connect("223.5.5.5:53")
        .or_else(|_| sock.connect("1.1.1.1:53"))
    })
    .is_ok()
}

#[cfg(any(desktop, mobile, test))]
fn resolve_domain_strategy(enable_ipv6: bool, ipv4_route: bool) -> &'static str {
  if !ipv4_route {
    "ipv6_only"
  } else if enable_ipv6 {
    "prefer_ipv4"
  } else {
    "ipv4_only"
  }
}

#[cfg(any(desktop, mobile, test))]
fn build_dns_block_with_mode(
  detour: &str,
  enable_ipv6: bool,
  ipv4_route: bool,
  allow_local: bool,
) -> Value {
  let strategy = resolve_domain_strategy(enable_ipv6, ipv4_route);
  if ipv4_route {
    if detour == "direct" && allow_local {
      return json!({
        "servers": [
          {
            "type": "local",
            "tag": "direct_dns",
            "detour": "direct"
          }
        ],
        "final": "direct_dns",
        "strategy": strategy
      });
    }
    return json!({
      "servers": [
        {
          "type": "udp",
          "tag": "direct_dns",
          "server": "223.5.5.5",
          "detour": detour
        }
      ],
      "final": "direct_dns",
      "strategy": strategy
    });
  }
  json!({
    "servers": [
      {
        "type": "udp",
        "tag": "direct_dns_v6",
        "server": "2400:3200::1",
        "detour": detour
      }
    ],
    "final": "direct_dns_v6",
    "strategy": strategy
  })
}

#[cfg(any(desktop, mobile, test))]
fn build_dns_block(detour: &str, enable_ipv6: bool, ipv4_route: bool) -> Value {
  build_dns_block_with_mode(detour, enable_ipv6, ipv4_route, !cfg!(mobile))
}

#[cfg(any(desktop, mobile, test))]
fn build_bypass_dns_block(enable_ipv6: bool, ipv4_route: bool) -> Value {
  build_dns_block("direct_bypass", enable_ipv6, ipv4_route)
}

#[cfg(any(desktop, mobile, test))]
fn build_direct_dns_block(enable_ipv6: bool, ipv4_route: bool) -> Value {
  build_dns_block("direct", enable_ipv6, ipv4_route)
}

#[derive(Debug, Clone)]
#[cfg_attr(not(desktop), allow(dead_code))]
pub struct RelayOutboundSpec {
  pub outbound: Value,
  pub bypass_tun: bool,
  pub label: String,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(desktop), allow(dead_code))]
pub struct ChainedAccountSpec {
  pub account_uuid: String,
  pub landing_url: String,
}

pub fn build_manual_proxy_outbound(
  raw_url: &str,
  tag: &str,
  detour: Option<&str>,
  bind_interface: Option<&str>,
) -> Result<Value, String> {
  let parsed = crate::platform::parse_account_proxy(raw_url)?
    .ok_or_else(|| "代理地址不能为空".to_string())?;
  let server = parsed
    .host_str()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .ok_or_else(|| "代理地址缺少主机名".to_string())?
    .trim_matches(['[', ']'])
    .to_string();
  let port = parsed
    .port_or_known_default()
    .ok_or_else(|| "代理地址缺少端口".to_string())?;

  let mut out = serde_json::Map::new();
  out.insert("tag".to_string(), json!(tag));
  out.insert("server".to_string(), json!(server));
  out.insert("server_port".to_string(), json!(port));

  match parsed.scheme().to_ascii_lowercase().as_str() {
    "http" => {
      out.insert("type".to_string(), json!("http"));
    }
    "https" => {
      out.insert("type".to_string(), json!("http"));
      out.insert("tls".to_string(), json!({ "enabled": true }));
    }
    "socks" | "socks5" | "socks5h" => {
      out.insert("type".to_string(), json!("socks"));
      out.insert("version".to_string(), json!("5"));
    }
    other => return Err(format!("不支持的链式代理协议: {other}")),
  }

  let user = percent_decode(parsed.username());
  if !user.is_empty() {
    out.insert("username".to_string(), json!(user));
  }
  if let Some(pass_raw) = parsed.password() {
    let pass = percent_decode(pass_raw);
    if !pass.is_empty() {
      out.insert("password".to_string(), json!(pass));
    }
  }

  if let Some(d) = detour.map(str::trim).filter(|s| !s.is_empty()) {
    out.insert("detour".to_string(), json!(d));
  } else if let Some(iface) = bind_interface.map(str::trim).filter(|s| !s.is_empty()) {
    out.insert("bind_interface".to_string(), json!(iface));
  }

  Ok(Value::Object(out))
}

pub fn resolve_relay_outbound(
  relay: &crate::storage::RelayProxyConfig,
) -> Option<RelayOutboundSpec> {
  if !relay.enabled {
    return None;
  }
  // Legacy pool-based relay bindings are ignored: only the manual
  // independent-proxy address is honored.
  let manual = relay
    .manual_url
    .as_deref()
    .map(str::trim)
    .filter(|s| !s.is_empty())?;
  let ob = build_manual_proxy_outbound(manual, "out_relay", None, None).ok()?;
  Some(RelayOutboundSpec {
    outbound: ob,
    bypass_tun: relay.bypass_tun,
    label: manual.to_string(),
  })
}

#[cfg(any(desktop, mobile, test))]
fn apply_outbound_domain_resolver(
  ob: &mut serde_json::Map<String, Value>,
  dns_tag: &str,
  strategy: &str,
) {
  ob.remove("domain_strategy");
  ob.entry("domain_resolver".to_string())
    .or_insert_with(|| json!({ "server": dns_tag, "strategy": strategy }));
}

#[cfg(any(desktop, mobile, test))]
pub fn build_singbox_config_full(
  relay: Option<&RelayOutboundSpec>,
  relay_port: Option<u16>,
  chained: &[(u16, &ChainedAccountSpec)],
  bypass_iface: Option<&str>,
  enable_ipv6: bool,
) -> Value {
  let ipv4_route = has_ipv4_route();
  let domain_strategy = resolve_domain_strategy(enable_ipv6, ipv4_route);
  let dns_tag = if ipv4_route { "direct_dns" } else { "direct_dns_v6" };
  let mut inbounds = Vec::with_capacity(chained.len() + 1);
  let mut outbounds = Vec::with_capacity(chained.len() + 3);
  let mut rules = Vec::with_capacity(chained.len() + 1);
  let mut any_bypass = false;

  if let Some(relay_spec) = relay {
    let mut ob = match relay_spec.outbound.clone() {
      Value::Object(map) => map,
      _ => serde_json::Map::new(),
    };
    sanitize_singbox_outbound(&mut ob);
    ob.insert("tag".to_string(), json!("out_relay"));
    apply_outbound_domain_resolver(&mut ob, dns_tag, domain_strategy);
    if relay_spec.bypass_tun {
      if let Some(iface) = bypass_iface {
        ob.insert("bind_interface".to_string(), json!(iface));
        any_bypass = true;
      }
    }
    outbounds.push(Value::Object(ob));

    if let Some(rp) = relay_port {
      inbounds.push(json!({
        "type": "mixed",
        "tag": "in_relay",
        "listen": "127.0.0.1",
        "listen_port": rp,
        "users": local_inbound_users(),
      }));
      rules.push(json!({
        "inbound": ["in_relay"],
        "outbound": "out_relay",
      }));
    }

    for (idx, (port, spec)) in chained.iter().enumerate() {
      let in_tag = format!("in_chain_{idx}");
      let out_tag = format!("out_chain_{idx}");
      if let Ok(mut ob_val) =
        build_manual_proxy_outbound(&spec.landing_url, &out_tag, Some("out_relay"), None)
      {
        if let Some(map) = ob_val.as_object_mut() {
          apply_outbound_domain_resolver(map, dns_tag, domain_strategy);
        }
        inbounds.push(json!({
          "type": "mixed",
          "tag": in_tag,
          "listen": "127.0.0.1",
          "listen_port": port,
          "users": local_inbound_users(),
        }));
        outbounds.push(ob_val);
        rules.push(json!({
          "inbound": [in_tag],
          "outbound": out_tag,
        }));
      }
    }
  }

  let default_resolver = json!({ "server": dns_tag, "strategy": domain_strategy });
  outbounds.push(json!({
    "type": "direct",
    "tag": "direct",
    "domain_resolver": default_resolver,
  }));
  if any_bypass {
    if let Some(iface) = bypass_iface {
      outbounds.push(json!({
        "type": "direct",
        "tag": "direct_bypass",
        "bind_interface": iface,
        "domain_resolver": default_resolver,
      }));
    }
  }

  // Local inbounds must not reach loopback/private targets (SSRF guard);
  // evaluated before per-inbound outbound rules.
  let mut all_rules = vec![json!({
    "ip_cidr": [
      "127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16",
      "169.254.0.0/16", "100.64.0.0/10", "0.0.0.0/8",
      "::1/128", "fc00::/7", "fe80::/10"
    ],
    "action": "reject",
  })];
  all_rules.extend(rules);
  let mut root = json!({
    "log": { "level": "error" },
    "inbounds": inbounds,
    "outbounds": outbounds,
    "route": {
      "default_domain_resolver": default_resolver,
      "rules": all_rules,
      "final": "direct",
    }
  });
  if let Some(obj) = root.as_object_mut() {
    if any_bypass && bypass_iface.is_some() {
      obj.insert("dns".to_string(), build_bypass_dns_block(enable_ipv6, ipv4_route));
    } else {
      obj.insert("dns".to_string(), build_direct_dns_block(enable_ipv6, ipv4_route));
    }
  }
  root
}

pub(crate) fn apply_probe_route_info(
  mut result: crate::platform::ProxyTestResult,
  route_tag: &str,
  exit_info: Option<(String, Option<String>)>,
) -> crate::platform::ProxyTestResult {
  result.route_label = Some(route_tag.to_string());
  if let Some((ip, loc)) = exit_info {
    let loc_part = loc
      .as_ref()
      .map(|l| format!(" ({l})"))
      .unwrap_or_default();
    result.exit_ip = Some(ip.clone());
    result.exit_location = loc;
    result.message = format!("{route_tag} · {} · 出口 IP {ip}{loc_part}", result.message);
  } else if result.ok {
    result.message = format!("{route_tag} · {} · 出口 IP 获取超时", result.message);
  } else {
    result.message = format!("{route_tag} · {}", result.message);
  }
  result
}

#[cfg(desktop)]
mod desktop_runtime {
  use super::*;
  use std::collections::HashMap;
  use std::path::PathBuf;
  use std::process::{Child, Command, Stdio};
  use std::sync::atomic::{AtomicU64, Ordering};
  use std::sync::{Mutex, OnceLock};
  use tauri::{AppHandle, Manager};

  struct ManagedChild {
    config_hash: String,
    config_path: PathBuf,
    bin_path: PathBuf,
    ports: Vec<u16>,
    child: Child,
  }

  static SYNC_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
  static CONFIG_SEQ: AtomicU64 = AtomicU64::new(1);
  static SHUTDOWN_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
  static WATCHDOG_STARTED: OnceLock<()> = OnceLock::new();
  static CHILD_STATE: OnceLock<Mutex<Option<ManagedChild>>> = OnceLock::new();
  static CHAINED_ACCOUNT_URLS: OnceLock<std::sync::RwLock<HashMap<String, Url>>> =
    OnceLock::new();
  static RELAY_LOCAL_URL: OnceLock<std::sync::RwLock<Option<Url>>> = OnceLock::new();
  static RUNTIME_STDERR_LINES: OnceLock<Mutex<std::collections::VecDeque<(std::time::Instant, String)>>> =
    OnceLock::new();

  fn sanitize_singbox_stderr_line(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
      return None;
    }
    let cleaned = trimmed
      .strip_prefix("ERROR[")
      .or_else(|| trimmed.strip_prefix("WARN["))
      .or_else(|| trimmed.strip_prefix("FATAL["))
      .and_then(|rest| rest.split_once(']').map(|(_, after)| after.trim()))
      .unwrap_or(trimmed);
    if cleaned.is_empty() {
      return None;
    }
    Some(cleaned.chars().take(160).collect())
  }

  fn spawn_stderr_drainer(
    child: &mut Child,
    capture_ring: bool,
  ) -> Option<(Option<std::sync::Arc<Mutex<Vec<String>>>>, std::thread::JoinHandle<()>)> {
    let stderr = child.stderr.take()?;
    let local_buf = if capture_ring {
      None
    } else {
      Some(std::sync::Arc::new(Mutex::new(Vec::<String>::new())))
    };
    let local_buf_clone = local_buf.clone();
    let handle = std::thread::spawn(move || {
      use std::io::{BufRead, BufReader};
      let reader = BufReader::new(stderr);
      for line in reader.lines().map_while(Result::ok) {
        let Some(cleaned) = sanitize_singbox_stderr_line(&line) else {
          continue;
        };
        if capture_ring {
          let ring = RUNTIME_STDERR_LINES.get_or_init(|| Mutex::new(std::collections::VecDeque::new()));
          if let Ok(mut guard) = ring.lock() {
            while guard.len() >= 16 {
              guard.pop_front();
            }
            guard.push_back((std::time::Instant::now(), cleaned));
          }
        } else if let Some(ref buf) = local_buf_clone {
          if let Ok(mut guard) = buf.lock() {
            if guard.len() >= 16 {
              guard.remove(0);
            }
            guard.push(cleaned);
          }
        }
      }
    });
    Some((local_buf, handle))
  }

  pub fn recent_runtime_stderr_hint() -> Option<String> {
    let ring = RUNTIME_STDERR_LINES.get()?;
    let guard = ring.lock().ok()?;
    let now = std::time::Instant::now();
    guard
      .iter()
      .rev()
      .find(|(ts, _)| now.duration_since(*ts) <= Duration::from_secs(12))
      .map(|(_, line)| line.clone())
  }

  pub fn is_runtime_alive() -> bool {
    if let Some(lock) = CHILD_STATE.get() {
      if let Ok(mut guard) = lock.lock() {
        if let Some(ref mut managed) = *guard {
          if matches!(managed.child.try_wait(), Ok(None)) {
            return true;
          }
        }
      }
    }
    false
  }

  pub fn is_managed_local_port(port: u16) -> bool {
    if port == 0 {
      return false;
    }
    if let Some(lock) = CHILD_STATE.get() {
      if let Ok(guard) = lock.lock() {
        if let Some(ref managed) = *guard {
          if managed.ports.contains(&port) {
            return true;
          }
        }
      }
    }
    false
  }

  /// sing-box 只允许从应用同目录（打包内置）解析；debug 构建额外允许
  /// 仓库 binaries/ 开发路径。禁止 PATH 回退与裸命令名，避免 PATH 劫持
  /// 或当前目录植入同名可执行文件被当作内核启动。
  pub(super) fn singbox_binary_candidates(
    exe_dir: Option<&std::path::Path>,
    manifest_dir: &std::path::Path,
  ) -> Vec<PathBuf> {
    #[cfg(windows)]
    let exe_name = "sing-box.exe";
    #[cfg(not(windows))]
    let exe_name = "sing-box";

    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir {
      candidates.push(dir.join(exe_name));
    }

    if cfg!(debug_assertions) {
      let target_triple = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
      } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
      } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
      } else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        "aarch64-pc-windows-msvc"
      } else {
        ""
      };
      if !target_triple.is_empty() {
        let dev_name = if cfg!(windows) {
          format!("sing-box-{target_triple}.exe")
        } else {
          format!("sing-box-{target_triple}")
        };
        candidates.push(manifest_dir.join("binaries").join(dev_name));
      }
    }

    candidates
  }

  pub fn resolve_singbox_binary() -> Result<PathBuf, String> {
    let exe_dir = std::env::current_exe()
      .ok()
      .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()));
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for cand in singbox_binary_candidates(exe_dir.as_deref(), &manifest_dir) {
      if cand.is_file() {
        return Ok(cand);
      }
    }

    Err("未找到内置 sing-box 核心可执行文件，请检查安装完整性或运行 scripts/fetch-sing-box.mjs".to_string())
  }

  fn allocate_free_ports(count: usize) -> Result<Vec<u16>, String> {
    let mut held = Vec::with_capacity(count);
    let mut ports = Vec::with_capacity(count);
    for _ in 0..count {
      let l = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("分配本地代理端口失败: {e}"))?;
      let port = l
        .local_addr()
        .map_err(|e| format!("读取本地代理端口失败: {e}"))?
        .port();
      ports.push(port);
      held.push(l);
    }
    drop(held);
    Ok(ports)
  }

  fn spawn_singbox_process(bin: &PathBuf, config_path: &PathBuf) -> Result<Child, String> {
    let mut cmd = Command::new(bin);
    cmd
      .arg("run")
      .arg("-c")
      .arg(config_path)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::piped());
    #[cfg(windows)]
    {
      use std::os::windows::process::CommandExt;
      const CREATE_NO_WINDOW: u32 = 0x0800_0000;
      cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd
      .spawn()
      .map_err(|e| format!("启动 sing-box 内核失败: {e}"))?;
    #[cfg(windows)]
    crate::platform::assign_child_to_kill_on_close_job(&child);
    Ok(child)
  }

  async fn wait_ports_ready(ports: &[u16], child: &mut Child) -> Result<(), String> {
    let mut check_ports: Vec<u16> = Vec::new();
    if let Some(&first) = ports.first() {
      check_ports.push(first);
    }
    if let Some(&last) = ports.last() {
      if !check_ports.contains(&last) {
        check_ports.push(last);
      }
    }
    if check_ports.is_empty() {
      return Ok(());
    }
    for _ in 0..25 {
      if let Ok(Some(status)) = child.try_wait() {
        let mut stderr_msg = String::new();
        if let Some(mut err) = child.stderr.take() {
          use std::io::Read;
          let _ = err.read_to_string(&mut stderr_msg);
        }
        let detail = stderr_msg.trim();
        return Err(if detail.is_empty() {
          format!("sing-box 启动后异常退出 ({status})")
        } else {
          format!("sing-box 启动失败: {}", detail.chars().take(240).collect::<String>())
        });
      }
      let mut all_ready = true;
      for port in &check_ports {
        let addr = format!("127.0.0.1:{port}");
        if tokio::net::TcpStream::connect(&addr).await.is_err() {
          all_ready = false;
          break;
        }
      }
      if all_ready {
        return Ok(());
      }
      tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("等待 sing-box 本地端口就绪超时".to_string())
  }

  fn ensure_watchdog_started() {
    WATCHDOG_STARTED.get_or_init(|| {
      tokio::spawn(async {
        let mut backoff_secs: u64 = 15;
        let mut consecutive_failures: u8 = 0;
        let mut last_healthy = std::time::Instant::now();
        loop {
          tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
          if SHUTDOWN_REQUESTED.load(Ordering::Relaxed) {
            backoff_secs = 15;
            consecutive_failures = 0;
            continue;
          }
          if consecutive_failures >= 5 {
            continue;
          }
          let exited_info = CHILD_STATE.get().and_then(|lock| {
            lock.lock().ok().and_then(|mut guard| {
              let managed = guard.as_mut()?;
              if matches!(managed.child.try_wait(), Ok(Some(_))) && managed.config_path.is_file() {
                Some((
                  managed.config_hash.clone(),
                  managed.bin_path.clone(),
                  managed.config_path.clone(),
                  managed.ports.clone(),
                ))
              } else {
                if last_healthy.elapsed() >= Duration::from_secs(60) {
                  backoff_secs = 15;
                  consecutive_failures = 0;
                }
                None
              }
            })
          });
          let Some((expected_hash, bin_path, config_path, ports)) = exited_info else {
            continue;
          };
          match spawn_singbox_process(&bin_path, &config_path) {
            Ok(mut new_child) => {
              if wait_ports_ready(&ports, &mut new_child).await.is_ok() {
                let _ = spawn_stderr_drainer(&mut new_child, true);
                let mut swapped = false;
                if let Some(lock) = CHILD_STATE.get() {
                  if let Ok(mut guard) = lock.lock() {
                    if let Some(ref mut managed) = *guard {
                      if managed.config_hash == expected_hash {
                        managed.child = new_child;
                        swapped = true;
                      } else {
                        let _ = new_child.kill();
                        let _ = new_child.wait();
                      }
                    } else {
                      let _ = new_child.kill();
                      let _ = new_child.wait();
                    }
                  }
                }
                if swapped {
                  eprintln!("[sing-box] 检测到核心进程退出，已自动拉起恢复监听");
                  backoff_secs = 15;
                  consecutive_failures = 0;
                  last_healthy = std::time::Instant::now();
                  continue;
                }
              } else {
                let _ = new_child.kill();
                let _ = new_child.wait();
              }
            }
            Err(_) => {}
          }
          consecutive_failures = consecutive_failures.saturating_add(1);
          backoff_secs = (backoff_secs.saturating_mul(2)).min(300);
        }
      });
    });
  }

  pub fn shutdown_all() {
    SHUTDOWN_REQUESTED.store(true, Ordering::Relaxed);
    if let Some(lock) = CHILD_STATE.get() {
      if let Ok(mut guard) = lock.lock() {
        if let Some(mut managed) = guard.take() {
          let _ = managed.child.kill();
          let _ = managed.child.wait();
          let _ = std::fs::remove_file(&managed.config_path);
        }
      }
    }
    if let Some(map) = CHAINED_ACCOUNT_URLS.get() {
      if let Ok(mut w) = map.write() {
        w.clear();
      }
    }
    if let Some(lock) = RELAY_LOCAL_URL.get() {
      if let Ok(mut w) = lock.write() {
        *w = None;
      }
    }
  }

  pub fn get_chained_account_proxy(account_uuid: &str) -> Option<Url> {
    CHAINED_ACCOUNT_URLS
      .get()
      .and_then(|m| m.read().ok())
      .and_then(|r| r.get(account_uuid).cloned())
  }

  #[allow(dead_code)]
  pub fn get_relay_local_proxy() -> Option<Url> {
    RELAY_LOCAL_URL
      .get()
      .and_then(|m| m.read().ok())
      .and_then(|r| r.clone())
  }

  fn runtime_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
      .path()
      .app_data_dir()
      .map_err(|e| format!("获取应用数据目录失败: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
    Ok(dir)
  }

  fn detect_physical_bypass_interface() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
      for family in ["inet", "inet6"] {
        let Ok(out) = Command::new("netstat")
          .args(["-rn", "-f", family])
          .stdin(Stdio::null())
          .output()
        else {
          continue;
        };
        if out.status.success() {
          let stdout = String::from_utf8_lossy(&out.stdout);
          if let Some(iface) = parse_macos_bypass_interface(&stdout) {
            return Some(iface);
          }
        }
      }
      return None;
    }
    #[cfg(target_os = "windows")]
    {
      use std::os::windows::process::CommandExt;
      const CREATE_NO_WINDOW: u32 = 0x0800_0000;
      let script = r#"
        $routes = Get-NetRoute -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.DestinationPrefix -in @('0.0.0.0/0', '0.0.0.0/1', '128.0.0.0/1') } | Sort-Object { $_.RouteMetric + $_.InterfaceMetric }
        $adapters = @{}
        Get-NetAdapter -ErrorAction SilentlyContinue | ForEach-Object { $adapters[$_.ifIndex] = $_ }
        $items = @()
        foreach ($r in $routes) {
          $a = $adapters[$r.InterfaceIndex]
          if ($null -ne $a) {
            $items += [PSCustomObject]@{
              Name = [string]$a.Name
              Desc = [string]$a.InterfaceDescription
              Virtual = [bool]$a.Virtual
              Gw = [string]$r.NextHop
              Prefix = [string]$r.DestinationPrefix
            }
          }
        }
        $items | ConvertTo-Json -Compress
      "#;
      let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .ok()?;
      if !out.status.success() {
        return None;
      }
      let stdout = String::from_utf8_lossy(&out.stdout);
      return parse_windows_bypass_interface(&stdout);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
      None
    }
  }

  pub async fn sync_runtime(
    app: &AppHandle,
    relay: &crate::storage::RelayProxyConfig,
    accounts: &[crate::storage::AccountRecord],
  ) -> Result<(), String> {
    let _sync_guard = SYNC_LOCK.lock().await;
    SHUTDOWN_REQUESTED.store(false, Ordering::Relaxed);

    let relay_spec = resolve_relay_outbound(relay);
    let chained_specs: Vec<ChainedAccountSpec> = if relay_spec.is_some() {
      accounts
        .iter()
        .filter(|a| a.proxy_via_relay)
        .filter_map(|a| {
          let raw = a.proxy_url.as_deref()?.trim();
          if raw.is_empty() {
            return None;
          }
          let resolved = crate::platform::resolve_proxy_url_template_with_session(
            raw,
            a.provider_id.as_str(),
            &a.uuid,
            Some(&a.alias),
            a.proxy_session_nonce.as_deref(),
            false,
          );
          if build_manual_proxy_outbound(&resolved, "check", Some("out_relay"), None).is_err() {
            return None;
          }
          Some(ChainedAccountSpec {
            account_uuid: a.uuid.clone(),
            landing_url: resolved,
          })
        })
        .collect()
    } else {
      Vec::new()
    };

    let Some(relay_spec) = relay_spec else {
      shutdown_all();
      return Ok(());
    };

    let bypass_iface = if relay_spec.bypass_tun {
      detect_physical_bypass_interface()
    } else {
      None
    };

    let mut hasher = Sha256::new();
    hasher.update(if relay.enable_ipv6 { b"v6:1\n" } else { b"v6:0\n" });
    hasher.update(if has_ipv4_route() { b"v4:1\n" } else { b"v4:0\n" });
    hasher.update(bypass_iface.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\nRELAY|");
    hasher.update(if relay_spec.bypass_tun { b"1" } else { b"0" });
    hasher.update(b"|");
    hasher.update(relay_spec.outbound.to_string().as_bytes());
    hasher.update(b"\n");
    for cs in &chained_specs {
      hasher.update(b"CHAIN|");
      hasher.update(cs.account_uuid.as_bytes());
      hasher.update(b"|");
      hasher.update(cs.landing_url.as_bytes());
      hasher.update(b"\n");
    }
    let next_hash = format!("{:x}", hasher.finalize());

    {
      let lock = CHILD_STATE.get_or_init(|| Mutex::new(None));
      if let Ok(mut guard) = lock.lock() {
        if let Some(ref mut existing) = *guard {
          if existing.config_hash == next_hash
            && matches!(existing.child.try_wait(), Ok(None))
          {
            return Ok(());
          }
        }
      }
    }

    let rt_dir = runtime_dir(app)?;
    let bin = resolve_singbox_binary()?;
    let total_ports = 1 + chained_specs.len();
    let mut last_start_err: Option<String> = None;
    type StartedCore = (Vec<u16>, PathBuf, Child);
    let mut started: Option<(StartedCore, u16, Vec<u16>)> = None;
    for attempt in 0..3 {
      let ports = allocate_free_ports(total_ports)?;
      let relay_port = ports[0];
      let chain_ports = ports[1..].to_vec();
      let chained_entries: Vec<(u16, &ChainedAccountSpec)> = chain_ports
        .iter()
        .zip(chained_specs.iter())
        .map(|(p, s)| (*p, s))
        .collect();
      let cfg_json = build_singbox_config_full(
        Some(&relay_spec),
        Some(relay_port),
        &chained_entries,
        bypass_iface.as_deref(),
        relay.enable_ipv6,
      );
      let seq = CONFIG_SEQ.fetch_add(1, Ordering::Relaxed);
      let cfg_path = rt_dir.join(format!("sing-box-runtime-{seq}.json"));
      let cfg_bytes = match serde_json::to_vec_pretty(&cfg_json) {
        Ok(b) => b,
        Err(err) => return Err(format!("序列化 sing-box 配置失败: {err}")),
      };
      if let Err(err) = write_singbox_config_file(&cfg_path, &cfg_bytes) {
        return Err(format!("写入 sing-box 配置失败: {err}"));
      }
      match spawn_singbox_process(&bin, &cfg_path) {
        Ok(mut child) => {
          if let Err(err) = wait_ports_ready(&ports, &mut child).await {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&cfg_path);
            last_start_err = Some(err);
            if attempt < 2 {
              tokio::time::sleep(Duration::from_millis(80)).await;
            }
            continue;
          }
          started = Some(((ports, cfg_path, child), relay_port, chain_ports));
          break;
        }
        Err(err) => {
          let _ = std::fs::remove_file(&cfg_path);
          last_start_err = Some(err);
          continue;
        }
      }
    }

    let Some(((all_ports, cfg_path, mut child), relay_port, chain_ports)) = started else {
      return Err(last_start_err.unwrap_or_else(|| "启动 sing-box 内核失败".to_string()));
    };

    let next_relay_url = Url::parse(&local_proxy_url(relay_port)).ok();
    let mut next_chained_map: HashMap<String, Url> = HashMap::new();
    for (spec, port) in chained_specs.iter().zip(chain_ports.iter()) {
      if let Ok(u) = Url::parse(&local_proxy_url(*port)) {
        next_chained_map.insert(spec.account_uuid.clone(), u);
      }
    }
    if let Ok(mut w) = RELAY_LOCAL_URL
      .get_or_init(|| std::sync::RwLock::new(None))
      .write()
    {
      *w = next_relay_url;
    }
    if let Ok(mut w) = CHAINED_ACCOUNT_URLS
      .get_or_init(|| std::sync::RwLock::new(HashMap::new()))
      .write()
    {
      *w = next_chained_map;
    }

    let _ = spawn_stderr_drainer(&mut child, true);
    let prev = {
      let lock = CHILD_STATE.get_or_init(|| Mutex::new(None));
      let mut guard = lock.lock().map_err(|_| "sing-box 状态锁异常".to_string())?;
      std::mem::replace(
        &mut *guard,
        Some(ManagedChild {
          config_hash: next_hash,
          config_path: cfg_path,
          bin_path: bin.clone(),
          ports: all_ports,
          child,
        }),
      )
    };
    if let Some(mut old) = prev {
      let _ = old.child.kill();
      let _ = old.child.wait();
      let _ = std::fs::remove_file(&old.config_path);
    }
    ensure_watchdog_started();
    Ok(())
  }

  pub async fn probe_chained_proxy_temp(
    app: &AppHandle,
    relay_spec: &RelayOutboundSpec,
    landing_url: &str,
    entry_url: &str,
    enable_ipv6: bool,
  ) -> Result<crate::platform::ProxyTestResult, String> {
    let _ = build_manual_proxy_outbound(landing_url, "out_chain_0", Some("out_relay"), None)?;
    let bin = resolve_singbox_binary()?;
    let port = *allocate_free_ports(1)?
      .first()
      .ok_or_else(|| "分配本地链式测速端口失败".to_string())?;
    let bypass_iface = if relay_spec.bypass_tun {
      detect_physical_bypass_interface()
    } else {
      None
    };
    let chain_spec = ChainedAccountSpec {
      account_uuid: "probe".to_string(),
      landing_url: landing_url.to_string(),
    };
    let chained = [(port, &chain_spec)];
    let cfg_json = build_singbox_config_full(
      Some(relay_spec),
      None,
      &chained,
      bypass_iface.as_deref(),
      enable_ipv6,
    );
    let seq = CONFIG_SEQ.fetch_add(1, Ordering::Relaxed);
    let cfg_path = runtime_dir(app)?.join(format!("sing-box-chain-test-{seq}.json"));
    let cfg_bytes =
      serde_json::to_vec_pretty(&cfg_json).map_err(|e| format!("序列化链式测速配置失败: {e}"))?;
    write_singbox_config_file(&cfg_path, &cfg_bytes)
      .map_err(|e| format!("写入链式测速配置失败: {e}"))?;

    let mut child = match spawn_singbox_process(&bin, &cfg_path) {
      Ok(c) => c,
      Err(err) => {
        let _ = std::fs::remove_file(&cfg_path);
        return Err(err);
      }
    };
    if let Err(err) = wait_ports_ready(&[port], &mut child).await {
      let _ = child.kill();
      let _ = child.wait();
      let _ = std::fs::remove_file(&cfg_path);
      return Err(err);
    }
    let drainer = spawn_stderr_drainer(&mut child, false);

    let local_proxy = local_proxy_url(port);
    let mut result = crate::platform::test_account_proxy(entry_url, &local_proxy).await?;
    let exit_info = if result.ok {
      crate::platform::probe_proxy_exit_ip(&local_proxy).await
    } else {
      None
    };

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&cfg_path);
    let stderr_buf = if let Some((buf, handle)) = drainer {
      let _ = handle.join();
      buf
    } else {
      None
    };

    if !result.ok {
      if let Some(hint) = stderr_buf
        .as_ref()
        .and_then(|b| b.lock().ok())
        .and_then(|lines| lines.last().cloned())
      {
        if !result.message.contains(&hint) {
          result.message = format!("{} · 内核日志: {hint}", result.message);
        }
      }
    }
    let landing_target = Url::parse(landing_url)
      .ok()
      .and_then(|u| u.host_str().map(|h| match u.port() {
        Some(p) => format!("{h}:{p}"),
        None => h.to_string(),
      }))
      .unwrap_or_else(|| "落地代理".to_string());
    let route_tag = format!("中转({}) → 落地({landing_target})", relay_spec.label);
    Ok(apply_probe_route_info(result, &route_tag, exit_info))
  }
}

#[cfg(desktop)]
#[allow(unused_imports)]
pub use desktop_runtime::{
  get_chained_account_proxy, get_relay_local_proxy, is_managed_local_port, is_runtime_alive,
  probe_chained_proxy_temp, recent_runtime_stderr_hint, shutdown_all, sync_runtime,
};

#[cfg(not(desktop))]
pub fn is_runtime_alive() -> bool {
  true
}

#[cfg(not(desktop))]
pub fn is_managed_local_port(_port: u16) -> bool {
  false
}

#[cfg(not(desktop))]
pub fn recent_runtime_stderr_hint() -> Option<String> {
  None
}

#[cfg(desktop)]
#[allow(dead_code)]
pub fn last_sync_error() -> Option<String> {
  None
}

#[cfg(mobile)]
#[path = "singbox_mobile.rs"]
mod mobile_runtime;

#[cfg(mobile)]
#[allow(unused_imports)]
pub use mobile_runtime::{
  get_chained_account_proxy, get_relay_local_proxy, last_sync_error, probe_chained_proxy_temp,
  shutdown_all, sync_runtime,
};

#[cfg(not(any(desktop, mobile)))]
pub fn get_chained_account_proxy(_account_uuid: &str) -> Option<Url> {
  None
}

#[cfg(not(any(desktop, mobile)))]
#[allow(dead_code)]
pub fn get_relay_local_proxy() -> Option<Url> {
  None
}

#[cfg(not(any(desktop, mobile)))]
pub async fn probe_chained_proxy_temp(
  _app: &tauri::AppHandle,
  _relay_spec: &RelayOutboundSpec,
  _landing_url: &str,
  _entry_url: &str,
  _enable_ipv6: bool,
) -> Result<crate::platform::ProxyTestResult, String> {
  Err("当前平台不支持内置 sing-box 二级链式代理测试".to_string())
}

#[cfg(all(test, desktop))]
mod tests {
  use super::*;

  #[test]
  fn parse_macos_bypass_interface_detects_physical_after_tun() {
    let with_tun = "\
Routing tables
Internet:
Destination        Gateway            Flags               Netif Expire
default            link#27            UCSg                utun7
default            link#22            UCSIg               utun4
default            10.92.9.1          UGScIg                en7
";
    assert_eq!(
      parse_macos_bypass_interface(with_tun),
      Some("en7".to_string())
    );

    let without_tun = "\
Internet:
Destination        Gateway            Flags               Netif Expire
default            192.168.1.1        UGScIg                en0
";
    assert_eq!(parse_macos_bypass_interface(without_tun), None);

    let with_ipv6_zone = "\
Internet6:
Destination                             Gateway                         Flags         Netif Expire
default                                 fe80::1%utun4                   UGcIg         utun4
default                                 fe80::1%en0                     UGcIg           en0
";
    assert_eq!(
      parse_macos_bypass_interface(with_ipv6_zone),
      Some("en0".to_string())
    );

    let with_fakeip_route = "\
Internet:
Destination        Gateway            Flags               Netif Expire
default            192.168.1.1        UGScIg                en0
198.18/15          link#24            UCS                 utun6
";
    assert_eq!(
      parse_macos_bypass_interface(with_fakeip_route),
      Some("en0".to_string())
    );
  }

  #[test]
  fn parse_windows_bypass_interface_detects_physical_after_wintun() {
    let with_wintun = r#"[
      {"Name":"Shadowrocket","Desc":"Wintun Userspace Tunnel","Virtual":true,"Gw":"0.0.0.0"},
      {"Name":"Ethernet","Desc":"Realtek PCIe GbE","Virtual":false,"Gw":"192.168.1.1"}
    ]"#;
    assert_eq!(
      parse_windows_bypass_interface(with_wintun),
      Some("Ethernet".to_string())
    );

    let tun_split = r#"[
      {"Name":"WLAN","Desc":"Intel Wi-Fi 6E","Virtual":false,"Gw":"192.168.1.1","Prefix":"0.0.0.0/0"},
      {"Name":"Meta","Desc":"Meta Virtual Adapter","Virtual":false,"Gw":"0.0.0.0","Prefix":"0.0.0.0/1"},
      {"Name":"Meta","Desc":"Meta Virtual Adapter","Virtual":false,"Gw":"0.0.0.0","Prefix":"128.0.0.0/1"}
    ]"#;
    assert_eq!(
      parse_windows_bypass_interface(tun_split),
      Some("WLAN".to_string())
    );

    let direct_only = r#"{"Name":"WLAN","Desc":"Intel Wi-Fi","Virtual":false,"Gw":"192.168.1.1"}"#;
    assert_eq!(parse_windows_bypass_interface(direct_only), None);
  }

  #[test]
  fn sanitize_strips_insecure_by_default() {
    let mut ob = serde_json::Map::new();
    ob.insert("type".to_string(), json!("socks"));
    ob.insert(
      "tls".to_string(),
      json!({ "enabled": true, "insecure": true }),
    );
    sanitize_singbox_outbound(&mut ob);
    assert!(ob["tls"].get("insecure").is_none());
  }

  #[test]
  fn build_singbox_config_supports_two_hop_detour_chain() {
    let relay_cfg = crate::storage::RelayProxyConfig {
      enabled: true,
      pool_id: None,
      node_id: None,
      manual_url: Some("socks5://relay.example.com:1080".to_string()),
      bypass_tun: true,
      enable_ipv6: false,
    };
    let relay_spec = resolve_relay_outbound(&relay_cfg).expect("relay spec");
    let chain = ChainedAccountSpec {
      account_uuid: "11111111-1111-4111-8111-111111111111".to_string(),
      landing_url: "socks5://user1:pass1@1.2.3.4:1080".to_string(),
    };
    let cfg = build_singbox_config_full(
      Some(&relay_spec),
      Some(28100),
      &[(28101, &chain)],
      Some("en0"),
      false,
    );
    assert_eq!(cfg["outbounds"][0]["tag"], json!("out_relay"));
    assert_eq!(cfg["outbounds"][0]["bind_interface"], json!("en0"));
    assert_eq!(cfg["outbounds"][1]["tag"], json!("out_chain_0"));
    assert_eq!(cfg["outbounds"][1]["detour"], json!("out_relay"));
    assert!(cfg["outbounds"][1].get("bind_interface").is_none());
    assert_eq!(cfg["inbounds"].as_array().unwrap().len(), 2);

    if let Ok(bin) = desktop_runtime::resolve_singbox_binary() {
      let tmp = std::env::temp_dir().join(format!("singbox-chain-{}.json", uuid::Uuid::new_v4()));
      std::fs::write(&tmp, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
      let status = std::process::Command::new(&bin)
        .arg("check")
        .arg("-c")
        .arg(&tmp)
        .status()
        .unwrap();
      let _ = std::fs::remove_file(&tmp);
      assert!(status.success(), "sing-box check failed for 2-hop chain config");
    }
  }

  #[test]
  fn singbox_binary_candidates_never_fall_back_to_path() {
    let exe_dir_buf = std::env::temp_dir().join("labs-app");
    let manifest_dir_buf = std::env::temp_dir().join("repo-src-tauri");
    let exe_dir = exe_dir_buf.as_path();
    let manifest_dir = manifest_dir_buf.as_path();
    let candidates =
      desktop_runtime::singbox_binary_candidates(Some(exe_dir), manifest_dir);
    // 首选且 release 下唯一候选：应用同目录内置二进制（绝对路径）。
    assert_eq!(candidates[0].parent(), Some(exe_dir));
    assert!(candidates.iter().all(|c| c.is_absolute()));
    // 不得出现裸命令名（PATH 查找）或 PATH 目录下的候选。
    assert!(candidates
      .iter()
      .all(|c| c.file_name().is_some_and(|n| n.to_string_lossy().starts_with("sing-box"))));
    if !cfg!(debug_assertions) {
      assert_eq!(candidates.len(), 1);
    }
    // 无 exe 目录时 release 下无任何候选，绝不退到 PATH。
    let no_exe = desktop_runtime::singbox_binary_candidates(None, manifest_dir);
    if !cfg!(debug_assertions) {
      assert!(no_exe.is_empty());
    }
  }
}
