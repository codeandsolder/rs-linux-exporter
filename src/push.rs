use crate::config::AppConfig;
use lurkmoar::{Client, ClientBuilder, Error};
use std::io;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use tokio::{runtime::Handle, sync::oneshot};

static CLIENT: OnceLock<Client> = OnceLock::new();

pub fn start(
    config: &'static AppConfig,
    runtime: Handle,
) -> io::Result<Option<oneshot::Receiver<Error>>> {
    let Some(url) = config.push_url.as_deref() else {
        return Ok(None);
    };

    CLIENT
        .set(
            ClientBuilder::new(url)
                .timeout(Duration::from_millis(config.push_timeout_ms))
                .retry_interval(Duration::from_secs(1))
                .spill_after(Duration::from_secs(config.push_spill_after_seconds))
                .spool(&config.push_spool_dir, config.push_spool_max_bytes)
                .build()
                .map_err(io::Error::other)?,
        )
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "active metrics push already started",
            )
        })?;
    // Successful insertion guarantees initialization for the process lifetime.
    let sender = CLIENT.wait();

    let interval = Duration::from_millis(config.push_interval_ms);
    let (failure_tx, failure_rx) = oneshot::channel();
    let _worker = thread::Builder::new()
        .name("metrics-collect".into())
        .spawn(move || {
            let error = run_sampler(sender, interval, &runtime);
            let _ = failure_tx.send(error);
        })?;
    Ok(Some(failure_rx))
}

fn handle_submission(result: Result<(), Error>) -> Result<(), Error> {
    match result {
        Ok(()) => Ok(()),
        Err(Error::Closed) => Err(Error::Closed),
        Err(error) => {
            // A temporary full queue or a malformed sample must not
            // permanently stop the sampler.
            eprintln!("active metrics push enqueue failed: {error}");
            Ok(())
        }
    }
}

fn run_sampler(client: &Client, interval: Duration, runtime: &Handle) -> Error {
    let mut next_tick = Instant::now();
    loop {
        next_tick += interval;
        match crate::collect_fresh_text(runtime) {
            Ok(text) => {
                if let Err(error) = handle_submission(client.submit_prometheus_text(&text)) {
                    return error;
                }
            }
            Err(error) => eprintln!("active metrics collection failed: {error}"),
        }
        let now = Instant::now();
        if now < next_tick {
            thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }
}

pub fn append_health(text: &mut String) {
    let Some(client) = CLIENT.get() else {
        return;
    };
    text.push_str(&client.health_prometheus("metrics_push"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_closed_delivery_worker_is_terminal() {
        assert!(handle_submission(Err(Error::Backpressure)).is_ok());
        assert!(handle_submission(Err(Error::InvalidMetric("bad sample".to_owned()))).is_ok());
        assert!(handle_submission(Err(Error::PayloadTooLarge { bytes: 2, limit: 1 })).is_ok());
        assert!(handle_submission(Ok(())).is_ok());
        assert!(matches!(
            handle_submission(Err(Error::Closed)),
            Err(Error::Closed)
        ));
    }
}
