use reqwest::Client;
use std::path::Path;
use thiserror::Error;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("HTTP request error: {0}")]
    Request(#[from] reqwest::Error),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

pub async fn download_file(
    url: &str,
    dest: &Path,
    mut progress_callback: impl FnMut(u8),
) -> Result<(), DownloadError> {
    let client = Client::builder().timeout(std::time::Duration::from_secs(600)).build()?;
    let response = client.get(url).send().await?;

    if !response.status().is_success() {
        return Err(DownloadError::Request(
            response.error_for_status().unwrap_err(),
        ));
    }

    let total_size = response.content_length().unwrap_or(0);
    let mut downloaded: u64 = 0;

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let mut file = File::create(dest).await?;
    let mut stream = response.bytes_stream();

    use futures_util::StreamExt;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;

        if total_size > 0 {
            let percent = ((downloaded as f64 / total_size as f64) * 100.0) as u8;
            progress_callback(percent.min(100));
        }
    }

    file.flush().await?;
    tracing::info!(path = %dest.display(), size = downloaded, "download complete");
    Ok(())
}
