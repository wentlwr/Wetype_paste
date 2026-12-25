//! Shared daemon entry point used by both `wetype-paste run` and the
//! background launchers on macOS and Windows.

use crate::platform::{self, Backend};
use crate::sync::{self, SyncOptions};
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use wx_ime_sdk::{Client, ClientOptions, Error as SdkError};

pub struct DaemonOptions {
    pub state: PathBuf,
    pub name: Option<String>,
    pub sync: SyncOptions,
}

pub async fn run(options: DaemonOptions) -> Result<()> {
    platform::prepare_session();
    let name = sync::resolve_name(&options.state, options.name)?;
    let client =
        match Client::open_local(ClientOptions::new(&options.state, name.clone())) {
            Ok(client) => client,
            Err(SdkError::IdentityInUse) => {
                bail!(
                    "wetype-paste 服务正在运行并持有身份。\n{}",
                    platform::identity_in_use_hint()
                );
            }
            Err(error) => return Err(error).context("打开身份失败"),
        };
    let backend = Backend::detect()?;
    let device_name = client
        .local_device()
        .await
        .map(|device| device.name)
        .unwrap_or(name);
    crate::log_info!(
        "[wetype-paste] 剪贴板后端: {}，设备: {}",
        backend.describe(),
        device_name
    );
    let control = sync::control_socket_path(&options.state);
    sync::run(client, backend, options.sync, control).await
}
