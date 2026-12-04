use std::net::SocketAddr;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::FixedOffset;
use serde::Deserialize;
use webauthn_rs::prelude::Url;

/// Read from the TOML file given with `--config`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// sqlx SQLite URL, e.g. `sqlite:///var/lib/phoehnlix/phoehnlix.sqlite`.
    pub database: String,
    /// Where the bridge endpoint listens. LAN only; the bridge needs port 80.
    #[serde(default = "default_bridge_listen")]
    pub bridge_listen: SocketAddr,
    /// Where the web app listens. Publish it through a reverse proxy with TLS.
    #[serde(default = "default_app_listen")]
    pub app_listen: SocketAddr,
    /// The URL users open, e.g. `https://phoehnlix.example.org`. Passkeys are bound to its
    /// host name, so changing it invalidates them. Invite links point here.
    pub public_url: String,
    /// UTC offset used to turn birthdays into ages, e.g. `"+01:00"`. Must match the time zone
    /// the Kotlin version ran in, or ages differ slightly from the stored ones.
    #[serde(default = "default_zone")]
    pub birthday_utc_offset: String,
}

fn default_bridge_listen() -> SocketAddr {
    "0.0.0.0:80".parse().expect("valid address")
}

fn default_app_listen() -> SocketAddr {
    "127.0.0.1:8080".parse().expect("valid address")
}

fn default_zone() -> String {
    "+00:00".to_owned()
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read config {}", path.display()))?;
        let config: Config =
            toml::from_str(&text).with_context(|| format!("invalid config {}", path.display()))?;
        config.zone()?;
        config.public_url()?;
        Ok(config)
    }

    pub fn public_url(&self) -> Result<Url> {
        let url = Url::parse(&self.public_url)
            .with_context(|| format!("invalid public_url {:?}", self.public_url))?;
        if url.host_str().is_none() || url.path() != "/" {
            anyhow::bail!("public_url must be like https://host[:port], without a path");
        }
        Ok(url)
    }

    pub fn zone(&self) -> Result<FixedOffset> {
        self.birthday_utc_offset
            .parse()
            .with_context(|| format!("invalid birthday_utc_offset {:?}", self.birthday_utc_offset))
    }
}
