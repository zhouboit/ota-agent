use http_body_util::Full;
use hyper::body::Bytes;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use ota_monitor::SystemMetrics;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

fn prometheus_metrics(metrics: &SystemMetrics) -> String {
    format!(
        "# HELP ota_cpu_usage_percent CPU usage percentage\n\
         # TYPE ota_cpu_usage_percent gauge\n\
         ota_cpu_usage_percent {cpu}\n\
         # HELP ota_memory_usage_percent Memory usage percentage\n\
         # TYPE ota_memory_usage_percent gauge\n\
         ota_memory_usage_percent {mem}\n\
         # HELP ota_disk_usage_percent Disk usage percentage\n\
         # TYPE ota_disk_usage_percent gauge\n\
         ota_disk_usage_percent {disk}\n",
        cpu = metrics.cpu_usage,
        mem = metrics.memory_usage,
        disk = metrics.disk_usage,
    )
}

async fn handle_request(
    req: Request<hyper::body::Incoming>,
    metrics_rx: watch::Receiver<SystemMetrics>,
) -> Result<Response<Full<Bytes>>, BoxError> {
    let path = req.uri().path();

    match path {
        "/health" => {
            let body = Full::new(Bytes::from("healthy"));
            Ok(Response::builder().status(StatusCode::OK).body(body)?)
        }
        "/metrics" => {
            let metrics = metrics_rx.borrow().clone();
            let body = Full::new(Bytes::from(prometheus_metrics(&metrics)));
            Ok(Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
                .body(body)?)
        }
        _ => {
            let body = Full::new(Bytes::from("Not Found"));
            Ok(Response::builder().status(StatusCode::NOT_FOUND).body(body)?)
        }
    }
}

pub fn spawn_http_server(
    metrics_rx: watch::Receiver<SystemMetrics>,
) -> JoinHandle<Result<(), BoxError>> {
    let addr = "0.0.0.0:9527";

    tokio::spawn(async move {
        let listener = TcpListener::bind(addr).await?;
        tracing::info!("HTTP server listening on {}", addr);

        loop {
            let (stream, remote_addr) = listener.accept().await?;
            let io = TokioIo::new(stream);
            let metrics_rx = metrics_rx.clone();

            tokio::spawn(async move {
                if let Err(err) = http1::Builder::new()
                    .serve_connection(io, service_fn(move |req| {
                        handle_request(req, metrics_rx.clone())
                    }))
                    .await
                {
                    tracing::error!("error serving connection from {}: {}", remote_addr, err);
                }
            });
        }
    })
}
