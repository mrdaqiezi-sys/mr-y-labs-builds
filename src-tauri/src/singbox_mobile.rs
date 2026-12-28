use super::{
  apply_probe_route_info, build_manual_proxy_outbound, build_singbox_config_full,
  resolve_relay_outbound, ChainedAccountSpec, RelayOutboundSpec,
};
use crate::storage::{AccountRecord, RelayProxyConfig};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::net::TcpListener;
use std::sync::Mutex;
use tauri::AppHandle;
use url::Url;

type Start = unsafe extern "C" fn(*const c_char, *mut c_char, usize) -> usize;
type Stop = unsafe extern "C" fn(usize);

#[cfg(target_os = "ios")]
extern "C" {
  fn DiehaoSingBoxStart(config: *const c_char, error: *mut c_char, capacity: usize) -> usize;
  fn DiehaoSingBoxStop(handle: usize);
}

#[cfg(target_os = "ios")]
fn engine_api() -> Result<(Start, Stop), String> {
  Ok((DiehaoSingBoxStart, DiehaoSingBoxStop))
}

#[cfg(target_os = "android")]
fn engine_api() -> Result<(Start, Stop), String> {
  use libloading::Library;
  use std::sync::OnceLock;
  static API: OnceLock<Result<(Library, Start, Stop), String>> = OnceLock::new();
  let (_, start, stop) = API
    .get_or_init(|| unsafe {
      let load_error = |error| format!("加载移动端 sing-box 失败: {error}");
      let library = Library::new("libdiehao_sing_box.so").map_err(load_error)?;
      let start = *library
        .get::<Start>(b"DiehaoSingBoxStart\0")
        .map_err(load_error)?;
      let stop = *library.get::<Stop>(b"DiehaoSingBoxStop\0").map_err(load_error)?;
      Ok((library, start, stop))
    })
    .as_ref()
    .map_err(Clone::clone)?;
  Ok((*start, *stop))
}

struct Engine {
  handle: usize,
  stop: Stop,
}

impl Engine {
  fn start_config(config: Value) -> Result<Self, String> {
    let config = CString::new(config.to_string()).map_err(|err| err.to_string())?;
    let (start, stop) = engine_api()?;
    let mut error = [0 as c_char; 1024];
    let handle = unsafe { start(config.as_ptr(), error.as_mut_ptr(), error.len()) };
    if handle == 0 {
      let error = unsafe { CStr::from_ptr(error.as_ptr()) }.to_string_lossy();
      return Err(format!("启动移动端 sing-box 失败: {error}"));
    }
    Ok(Self { handle, stop })
  }
}

impl Drop for Engine {
  fn drop(&mut self) {
    unsafe { (self.stop)(self.handle) };
  }
}

struct Runtime {
  _engine: Option<Engine>,
  signature: [u8; 32],
  chained: HashMap<String, Url>,
  relay_url: Option<Url>,
}

struct RuntimeState {
  current: Option<Runtime>,
  generation: u64,
  closed: bool,
}

impl RuntimeState {
  const fn new() -> Self {
    Self {
      current: None,
      generation: 0,
      closed: false,
    }
  }
}

static RUNTIME: Mutex<RuntimeState> = Mutex::new(RuntimeState::new());
static LAST_SYNC_ERROR: Mutex<Option<String>> = Mutex::new(None);

pub fn last_sync_error() -> Option<String> {
  LAST_SYNC_ERROR.lock().ok().and_then(|g| g.clone())
}

fn set_last_sync_error(err: Option<String>) {
  if let Ok(mut guard) = LAST_SYNC_ERROR.lock() {
    *guard = err;
  }
}

fn is_runtime_listening(runtime: &Runtime) -> bool {
  let probe_url = runtime
    .relay_url
    .as_ref()
    .or_else(|| runtime.chained.values().next());
  let Some(url) = probe_url else {
    return true;
  };
  let Some(port) = url.port() else {
    return false;
  };
  let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
  std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(120)).is_ok()
}

fn allocate_ports(count: usize) -> Result<Vec<u16>, String> {
  let listeners = (0..count)
    .map(|_| TcpListener::bind("127.0.0.1:0"))
    .collect::<std::io::Result<Vec<_>>>();
  listeners
    .and_then(|listeners| {
      listeners
        .iter()
        .map(|listener| listener.local_addr().map(|address| address.port()))
        .collect()
    })
    .map_err(|error| format!("分配本地代理端口失败: {error}"))
}

fn loopback_url(port: u16) -> Url {
  Url::parse(&super::local_proxy_url(port)).expect("valid loopback proxy URL")
}

pub fn get_chained_account_proxy(account_uuid: &str) -> Option<Url> {
  RUNTIME
    .lock()
    .ok()
    .and_then(|state| state.current.as_ref()?.chained.get(account_uuid).cloned())
}

#[allow(dead_code)]
pub fn get_relay_local_proxy() -> Option<Url> {
  RUNTIME
    .lock()
    .ok()
    .and_then(|state| state.current.as_ref()?.relay_url.clone())
}

pub fn shutdown_all() {
  let previous = RUNTIME.lock().ok().and_then(|mut state| {
    state.closed = true;
    state.generation = state.generation.wrapping_add(1);
    state.current.take()
  });
  drop(previous);
}

pub async fn sync_runtime(
  relay: &RelayProxyConfig,
  accounts: &[AccountRecord],
) -> Result<(), String> {
  let enable_ipv6 = relay.enable_ipv6;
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

  let mut hasher = Sha256::new();
  hasher.update(if enable_ipv6 { b"v6:1" } else { b"v6:0" });
  hasher.update(if super::has_ipv4_route() { b"v4:1" } else { b"v4:0" });
  if let Some(ref rs) = relay_spec {
    hasher.update(b"RELAY|");
    hasher.update(rs.outbound.to_string().as_bytes());
    for cs in &chained_specs {
      hasher.update(b"|CHAIN|");
      hasher.update(cs.account_uuid.as_bytes());
      hasher.update(b"|");
      hasher.update(cs.landing_url.as_bytes());
    }
  }
  let signature: [u8; 32] = hasher.finalize().into();
  let gen = {
    let mut state = RUNTIME
      .lock()
      .map_err(|_| "移动端 sing-box 状态锁异常".to_string())?;
    if state.closed {
      return Ok(());
    }
    if relay_spec.is_none() && state.current.is_none() {
      return Ok(());
    }
    if state.current.as_ref().map(|runtime| runtime.signature) == Some(signature)
      && state.current.as_ref().is_some_and(is_runtime_listening)
    {
      set_last_sync_error(None);
      return Ok(());
    }
    state.generation = state.generation.wrapping_add(1);
    state.generation
  };
  tokio::task::spawn_blocking(move || {
    if relay_spec.is_none() {
      let mut state = RUNTIME
        .lock()
        .map_err(|_| "移动端 sing-box 状态锁异常".to_string())?;
      if state.closed || state.generation != gen {
        return Ok(());
      }
      let previous = state.current.take();
      drop(state);
      drop(previous);
      return Ok(());
    }
    let next = (|| {
      engine_api()?;
      let total_ports = 1 + chained_specs.len();
      let mut last_err = None;
      let mut started = None;
      for _ in 0..3 {
        let ports = allocate_ports(total_ports)?;
        let relay_port = ports[0];
        let chain_ports = ports[1..].to_vec();
        let chained_entries: Vec<(u16, &ChainedAccountSpec)> = chain_ports
          .iter()
          .zip(chained_specs.iter())
          .map(|(p, s)| (*p, s))
          .collect();
        let cfg = build_singbox_config_full(
          relay_spec.as_ref(),
          Some(relay_port),
          &chained_entries,
          None,
          enable_ipv6,
        );
        match Engine::start_config(cfg) {
          Ok(engine) => {
            started = Some((relay_port, chain_ports, engine));
            break;
          }
          Err(err) => {
            last_err = Some(err);
          }
        }
      }
      let (relay_port, chain_ports, engine) = match started {
        Some((rp, cp, eng)) => (rp, cp, Some(eng)),
        None => {
          return Err(last_err.unwrap_or_else(|| "启动移动端 sing-box 失败".to_string()))
        }
      };
      let relay_url = Some(loopback_url(relay_port));
      let mut chained = HashMap::<String, Url>::new();
      for (spec, port) in chained_specs.into_iter().zip(chain_ports) {
        chained.insert(spec.account_uuid, loopback_url(port));
      }
      Ok(Runtime {
        _engine: engine,
        signature,
        chained,
        relay_url,
      })
    })();
    match next {
      Ok(next) => {
        let mut state = RUNTIME
          .lock()
          .map_err(|_| "移动端 sing-box 状态锁异常".to_string())?;
        if state.closed || state.generation != gen {
          drop(state);
          drop(next);
          return Ok(());
        }
        let previous = state.current.replace(next);
        drop(state);
        drop(previous);
        set_last_sync_error(None);
        Ok(())
      }
      Err(error) => {
        set_last_sync_error(Some(error.clone()));
        Err(error)
      }
    }
  })
  .await
  .map_err(|error| {
    let msg = format!("移动端 sing-box 任务失败: {error}");
    set_last_sync_error(Some(msg.clone()));
    msg
  })?
}

pub async fn probe_chained_proxy_temp(
  _app: &AppHandle,
  relay_spec: &RelayOutboundSpec,
  landing_url: &str,
  entry_url: &str,
  enable_ipv6: bool,
) -> Result<crate::platform::ProxyTestResult, String> {
  let _ = build_manual_proxy_outbound(landing_url, "out_chain_0", Some("out_relay"), None)?;
  let relay_cloned = relay_spec.clone();
  let landing_owned = landing_url.to_string();
  let (port, engine) = tokio::task::spawn_blocking(move || {
    engine_api()?;
    let port = *allocate_ports(1)?
      .first()
      .ok_or_else(|| "分配本地链式测速端口失败".to_string())?;
    let chain_spec = ChainedAccountSpec {
      account_uuid: "probe".to_string(),
      landing_url: landing_owned,
    };
    let chained = [(port, &chain_spec)];
    let cfg = build_singbox_config_full(
      Some(&relay_cloned),
      None,
      &chained,
      None,
      enable_ipv6,
    );
    let engine = Engine::start_config(cfg)?;
    Ok::<_, String>((port, engine))
  })
  .await
  .map_err(|e| format!("链式代理测速任务失败: {e}"))??;

  let local_proxy = loopback_url(port).to_string();
  let (res, exit_info) = tokio::join!(
    crate::platform::test_account_proxy(entry_url, &local_proxy),
    crate::platform::probe_proxy_exit_ip(&local_proxy)
  );
  let _ = tokio::task::spawn_blocking(move || drop(engine)).await;

  let result = res?;
  let route_tag = format!("中转({}) → 落地代理", relay_spec.label);
  Ok(apply_probe_route_info(result, &route_tag, exit_info))
}
