use super::util::{detect_lan_ip, local_hostname};
use anyhow::{bail, Context, Result};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::ServerConfig;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 构建 rustls 服务端配置：优先加载自定义证书；否则加载/生成 `state/bridge/tls/` 下持久化的自签证书。
pub(crate) fn server_config(
    state_dir: &Path,
    cert_path: Option<&Path>,
    key_path: Option<&Path>,
    host_hint: Option<&str>,
) -> Result<Arc<ServerConfig>> {
    if let (Some(cert), Some(key)) = (cert_path, key_path) {
        let cert_path = resolve_path(state_dir, cert);
        let key_path = resolve_path(state_dir, key);
        let cert_pem = std::fs::read_to_string(&cert_path)
            .with_context(|| format!("读取 TLS 证书失败: {}", cert_path.display()))?;
        let key_pem = std::fs::read_to_string(&key_path)
            .with_context(|| format!("读取 TLS 私钥失败: {}", key_path.display()))?;
        let config = build_config(&cert_pem, &key_pem).context("加载自定义 TLS 证书/私钥失败")?;
        return Ok(Arc::new(config));
    }

    let tls_dir = state_dir.join("bridge").join("tls");
    let cert_path = tls_dir.join("cert.pem");
    let key_path = tls_dir.join("key.pem");
    if let (Ok(cert_pem), Ok(key_pem)) = (
        std::fs::read_to_string(&cert_path),
        std::fs::read_to_string(&key_path),
    ) {
        if let Ok(config) = build_config(&cert_pem, &key_pem) {
            return Ok(Arc::new(config));
        }
        // 证书损坏或与私钥不匹配：重新生成并覆盖
    }

    let (cert_pem, key_pem) = generate_self_signed(host_hint)?;
    let config = build_config(&cert_pem, &key_pem).context("构建自签 TLS 配置失败")?;
    if let Err(error) = write_files(&tls_dir, &cert_path, &key_path, &cert_pem, &key_pem) {
        crate::log_error!("[wetype-paste] 保存自签证书失败（本次使用临时证书）: {error}");
    }
    Ok(Arc::new(config))
}

fn resolve_path(state_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        state_dir.join(path)
    }
}

fn build_config(cert_pem: &str, key_pem: &str) -> Result<ServerConfig> {
    let certs = CertificateDer::pem_slice_iter(cert_pem.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("解析 TLS 证书 PEM 失败")?;
    if certs.is_empty() {
        bail!("TLS 证书 PEM 中没有证书");
    }
    let key =
        PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).context("解析 TLS 私钥 PEM 失败")?;
    // 显式指定 ring provider，不依赖全局 install_default（重复启动/测试互不影响）
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("TLS 协议版本配置失败")?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("TLS 证书与私钥不匹配或无效")?;
    Ok(config)
}

fn generate_self_signed(host_hint: Option<&str>) -> Result<(String, String)> {
    use rcgen::{CertificateParams, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};

    let mut names: Vec<String> = Vec::new();
    let mut push_unique = |name: &str| {
        let name = name.trim();
        if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            names.push(name.to_string());
        }
    };
    push_unique("localhost");
    push_unique("127.0.0.1");
    push_unique("::1");
    let lan_ip = detect_lan_ip().to_string();
    push_unique(&lan_ip);
    if let Some(hostname) = local_hostname() {
        push_unique(&hostname);
    }
    if let Some(hint) = host_hint {
        let bare = hint
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        if bare != "0.0.0.0" && bare != "::" {
            push_unique(&bare);
        }
    }

    let mut params = CertificateParams::new(names).context("生成证书参数失败")?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "wetype-paste LAN bridge");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key_pair = KeyPair::generate().context("生成 TLS 私钥失败")?;
    let cert = params.self_signed(&key_pair).context("签发自签证书失败")?;
    Ok((cert.pem(), key_pair.serialize_pem()))
}

fn write_files(
    tls_dir: &Path,
    cert_path: &Path,
    key_path: &Path,
    cert_pem: &str,
    key_pem: &str,
) -> std::io::Result<()> {
    super::util::create_private_dir(tls_dir)?;
    super::util::write_private(cert_path, cert_pem.as_bytes())?;
    super::util::write_private(key_path, key_pem.as_bytes())?;
    Ok(())
}
