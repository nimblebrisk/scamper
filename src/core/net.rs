use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use sha1::Digest;

const USER_AGENT: &str = concat!("scamper-server-manager/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checksum {
    Sha1(String),
    Sha256(String),
    Sha512(String),
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .build()
            .new_agent()
    })
}

/// Turn a network error into something worth showing to a person.
fn explain(err: ureq::Error, url: &str) -> anyhow::Error {
    let host = url.split('/').nth(2).unwrap_or(url);
    match err {
        ureq::Error::StatusCode(code) => anyhow::anyhow!("{host} answered with error {code}"),
        ureq::Error::HostNotFound => {
            anyhow::anyhow!("Couldn't reach {host}. Check your internet connection.")
        }
        other => anyhow::anyhow!("Couldn't reach {host}: {other}"),
    }
}

pub fn get_json<T: DeserializeOwned>(url: &str, query: &[(&str, &str)]) -> Result<T> {
    let request = agent().get(url).query_pairs(query.iter().copied());
    read_json(request.call().map_err(|e| explain(e, url))?, url)
}

/// Like `get_json`, but `None` if the site says there's no such thing.
pub fn find_json<T: DeserializeOwned>(url: &str) -> Result<Option<T>> {
    match agent().get(url).call() {
        Ok(response) if response.status() == 204 => Ok(None),
        Ok(response) => read_json(response, url).map(Some),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(explain(e, url)),
    }
}

pub fn post_json<T: DeserializeOwned>(url: &str, body: &impl serde::Serialize) -> Result<T> {
    read_json(agent().post(url).send_json(body).map_err(|e| explain(e, url))?, url)
}

fn read_json<T: DeserializeOwned>(mut response: ureq::http::Response<ureq::Body>, url: &str) -> Result<T> {
    response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_json()
        .with_context(|| format!("Unexpected reply from {url}"))
}

/// Download to `dest`, checking the checksum before the file gets its final name,
/// so a half-finished or damaged download is never mistaken for a good one.
pub fn download(
    url: &str,
    dest: &Path,
    checksum: Option<&Checksum>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut name = dest.file_name().context("Bad download path")?.to_os_string();
    name.push(".part");
    let part = dest.with_file_name(name);

    let result = (|| {
        let response = agent().get(url).call().map_err(|e| explain(e, url))?;
        let total = response.body().content_length();
        let mut reader = response.into_body().into_with_config().limit(u64::MAX).reader();
        let mut file = File::create(&part)
            .with_context(|| format!("Couldn't write to {}", part.display()))?;

        let mut sha1 = sha1::Sha1::new();
        let mut sha256 = sha2::Sha256::new();
        let mut sha512 = sha2::Sha512::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        progress(0, total);
        loop {
            if cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            let n = reader.read(&mut buf).context("The download was interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).context("Couldn't save the download. Is the disk full?")?;
            match checksum {
                Some(Checksum::Sha1(_)) => sha1.update(&buf[..n]),
                Some(Checksum::Sha256(_)) => sha256.update(&buf[..n]),
                Some(Checksum::Sha512(_)) => sha512.update(&buf[..n]),
                None => {}
            }
            done += n as u64;
            progress(done, total);
        }
        file.sync_all()?;

        let ok = match checksum {
            Some(Checksum::Sha1(want)) => hex(&sha1.finalize()).eq_ignore_ascii_case(want),
            Some(Checksum::Sha256(want)) => hex(&sha256.finalize()).eq_ignore_ascii_case(want),
            Some(Checksum::Sha512(want)) => hex(&sha512.finalize()).eq_ignore_ascii_case(want),
            None => total.is_none_or(|t| t == done),
        };
        if !ok {
            bail!("The download arrived damaged. Please try again.");
        }
        Ok(())
    })();

    match result {
        Ok(()) => fs::rename(&part, dest).context("Couldn't save the download"),
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
